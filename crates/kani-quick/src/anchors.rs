// SPDX-License-Identifier: AGPL-3.0-only
//! QtQuick-style anchors: `left`/`right`/`top`/`bottom`,
//! `horizontalCenter`/`verticalCenter`, `baseline`, `fill`, `centerIn`,
//! margins and offsets.
//!
//! Resolution is iterative and bounded (see [`resolve_anchors`]). Invalid
//! targets, conflicts and dependency cycles are reported as
//! [`AnchorProblem`] diagnostics and the offending constraint is ignored so a
//! broken binding never loops forever.

use crate::item::{ItemArena, ItemId};
use std::collections::{BTreeMap, BTreeSet};

/// Target of one anchor line: the parent item or a sibling, optionally
/// pointing at a specific line of that target (e.g. `anchors.left:
/// sibling.right`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AnchorTarget {
    /// The same line on the parent (e.g. `anchors.left: parent.left`).
    Parent,
    /// The same line on a sibling (`anchors.left: sibling.left`).
    Item(ItemId),
    /// A specific line on the parent (e.g. `anchors.left: parent.right`).
    ParentLine(AnchorLine),
    /// A specific line on a sibling (e.g. `anchors.left: sibling.right`).
    ItemLine(ItemId, AnchorLine),
}

impl AnchorTarget {
    fn item_id(self, parent: ItemId) -> ItemId {
        match self {
            AnchorTarget::Parent | AnchorTarget::ParentLine(_) => parent,
            AnchorTarget::Item(id) | AnchorTarget::ItemLine(id, _) => id,
        }
    }

    fn is_parent(self) -> bool {
        matches!(self, AnchorTarget::Parent | AnchorTarget::ParentLine(_))
    }

    fn line_for(self, default: AnchorLine) -> AnchorLine {
        match self {
            AnchorTarget::ParentLine(line) | AnchorTarget::ItemLine(_, line) => line,
            _ => default,
        }
    }
}

/// The individual anchor lines. Used by [`Anchors::set_line`] and diagnostics.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum AnchorLine {
    Left,
    Right,
    HorizontalCenter,
    Top,
    Bottom,
    VerticalCenter,
    Baseline,
}

impl AnchorLine {
    pub fn is_horizontal(self) -> bool {
        matches!(
            self,
            AnchorLine::Left | AnchorLine::Right | AnchorLine::HorizontalCenter
        )
    }

    pub fn is_vertical(self) -> bool {
        !self.is_horizontal()
    }
}

/// Four-sided margins in pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Margins {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Margins {
    pub const ZERO: Margins = Margins {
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

/// Anchor configuration attached to an item (`item.anchors`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Anchors {
    pub left: Option<AnchorTarget>,
    pub right: Option<AnchorTarget>,
    pub top: Option<AnchorTarget>,
    pub bottom: Option<AnchorTarget>,
    pub horizontal_center: Option<AnchorTarget>,
    pub vertical_center: Option<AnchorTarget>,
    pub baseline: Option<AnchorTarget>,
    /// Convenience that anchors all four edges to the target.
    pub fill: Option<AnchorTarget>,
    /// Convenience that centers both axes on the target.
    pub center_in: Option<AnchorTarget>,

    pub margins: Margins,
    pub left_margin: Option<f32>,
    pub right_margin: Option<f32>,
    pub top_margin: Option<f32>,
    pub bottom_margin: Option<f32>,

    pub left_offset: f32,
    pub right_offset: f32,
    pub top_offset: f32,
    pub bottom_offset: f32,
    pub horizontal_center_offset: f32,
    pub vertical_center_offset: f32,
    pub baseline_offset: f32,
}

impl Anchors {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn effective_left_margin(&self) -> f32 {
        self.left_margin.unwrap_or(self.margins.left)
    }

    pub fn effective_right_margin(&self) -> f32 {
        self.right_margin.unwrap_or(self.margins.right)
    }

    pub fn effective_top_margin(&self) -> f32 {
        self.top_margin.unwrap_or(self.margins.top)
    }

    pub fn effective_bottom_margin(&self) -> f32 {
        self.bottom_margin.unwrap_or(self.margins.bottom)
    }

    pub fn set_left(&mut self, target: AnchorTarget) {
        self.left = Some(target);
    }

    pub fn clear_left(&mut self) {
        self.left = None;
    }

    pub fn set_right(&mut self, target: AnchorTarget) {
        self.right = Some(target);
    }

    pub fn clear_right(&mut self) {
        self.right = None;
    }

    pub fn set_top(&mut self, target: AnchorTarget) {
        self.top = Some(target);
    }

    pub fn clear_top(&mut self) {
        self.top = None;
    }

    pub fn set_bottom(&mut self, target: AnchorTarget) {
        self.bottom = Some(target);
    }

    pub fn clear_bottom(&mut self) {
        self.bottom = None;
    }

    pub fn set_horizontal_center(&mut self, target: AnchorTarget) {
        self.horizontal_center = Some(target);
    }

    pub fn clear_horizontal_center(&mut self) {
        self.horizontal_center = None;
    }

    pub fn set_vertical_center(&mut self, target: AnchorTarget) {
        self.vertical_center = Some(target);
    }

    pub fn clear_vertical_center(&mut self) {
        self.vertical_center = None;
    }

    pub fn set_baseline(&mut self, target: AnchorTarget) {
        self.baseline = Some(target);
    }

    pub fn clear_baseline(&mut self) {
        self.baseline = None;
    }

    pub fn set_fill(&mut self, target: AnchorTarget) {
        self.fill = Some(target);
    }

    pub fn clear_fill(&mut self) {
        self.fill = None;
    }

    pub fn set_center_in(&mut self, target: AnchorTarget) {
        self.center_in = Some(target);
    }

    pub fn clear_center_in(&mut self) {
        self.center_in = None;
    }

    pub fn set_line(&mut self, line: AnchorLine, target: AnchorTarget) {
        match line {
            AnchorLine::Left => self.left = Some(target),
            AnchorLine::Right => self.right = Some(target),
            AnchorLine::HorizontalCenter => self.horizontal_center = Some(target),
            AnchorLine::Top => self.top = Some(target),
            AnchorLine::Bottom => self.bottom = Some(target),
            AnchorLine::VerticalCenter => self.vertical_center = Some(target),
            AnchorLine::Baseline => self.baseline = Some(target),
        }
    }

    pub fn clear_line(&mut self, line: AnchorLine) {
        match line {
            AnchorLine::Left => self.left = None,
            AnchorLine::Right => self.right = None,
            AnchorLine::HorizontalCenter => self.horizontal_center = None,
            AnchorLine::Top => self.top = None,
            AnchorLine::Bottom => self.bottom = None,
            AnchorLine::VerticalCenter => self.vertical_center = None,
            AnchorLine::Baseline => self.baseline = None,
        }
    }

    /// Anchor `source_line` to a specific line of the target, e.g.
    /// `set_anchor_to_line(AnchorLine::Left, AnchorTarget::Parent,
    /// AnchorLine::Right)` is QML `anchors.left: parent.right`.
    pub fn set_anchor_to_line(
        &mut self,
        source_line: AnchorLine,
        target: AnchorTarget,
        target_line: AnchorLine,
    ) {
        let resolved = match target {
            AnchorTarget::Parent | AnchorTarget::ParentLine(_) => {
                AnchorTarget::ParentLine(target_line)
            }
            AnchorTarget::Item(id) | AnchorTarget::ItemLine(id, _) => {
                AnchorTarget::ItemLine(id, target_line)
            }
        };
        self.set_line(source_line, resolved);
    }

    pub fn clear_all(&mut self) {
        *self = Anchors::default();
    }

    /// True when the horizontal axis is stretched between two edges
    /// (`fill` or both `left` and `right`).
    pub fn controls_width(&self) -> bool {
        self.fill.is_some() || (self.left.is_some() && self.right.is_some())
    }

    /// True when the vertical axis is stretched between two edges
    /// (`fill` or both `top` and `bottom`).
    pub fn controls_height(&self) -> bool {
        self.fill.is_some() || (self.top.is_some() && self.bottom.is_some())
    }

    pub fn has_any(&self) -> bool {
        self.left.is_some()
            || self.right.is_some()
            || self.top.is_some()
            || self.bottom.is_some()
            || self.horizontal_center.is_some()
            || self.vertical_center.is_some()
            || self.baseline.is_some()
            || self.fill.is_some()
            || self.center_in.is_some()
    }
}

/// A diagnostic emitted while resolving anchors.
#[derive(Clone, Debug, PartialEq)]
pub enum AnchorProblem {
    /// Two incompatible lines were set on the same axis; one was ignored using
    /// a deterministic precedence.
    Conflict { item: ItemId, horizontal: bool },
    /// An anchor referenced itself, a child, or an item that is neither parent
    /// nor sibling.
    InvalidTarget {
        item: ItemId,
        line: AnchorLine,
        target: AnchorTarget,
    },
    /// Anchor dependencies form a cycle; the back edge was ignored.
    Cycle {
        item: ItemId,
        target: ItemId,
        line: AnchorLine,
    },
    /// Anchors were still changing after the bounded pass limit.
    Unstable { item: ItemId },
}

/// Result of [`resolve_anchors`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AnchorReport {
    pub diagnostics: Vec<AnchorProblem>,
    pub passes: u32,
    pub changed: bool,
}

impl AnchorReport {
    pub fn has_problems(&self) -> bool {
        !self.diagnostics.is_empty()
    }
}

/// Maximum passes before stopping; acyclic anchor graphs converge in a few
/// passes (one per dependency depth).
pub const MAX_ANCHOR_PASSES: u32 = 16;

fn is_layout_container(type_name: &str) -> bool {
    matches!(
        type_name,
        "Row" | "Column" | "Grid" | "Flow" | "RowLayout" | "ColumnLayout" | "GridLayout"
    )
}

fn is_valid_target(arena: &ItemArena, item: ItemId, target: AnchorTarget) -> bool {
    let Some(parent) = arena.parent(item) else {
        return false;
    };
    if target.is_parent() {
        return arena.contains(parent);
    }
    let t = target.item_id(parent);
    if t == item || !arena.contains(t) {
        return false;
    }
    // Siblings (same parent) or the parent itself are valid.
    t == parent || arena.parent(t) == Some(parent)
}

/// Effective targets for each anchor line after fill/centerIn expansion and
/// disabled-line filtering.
#[derive(Clone, Copy, Debug, Default)]
struct EffLines {
    left: Option<AnchorTarget>,
    right: Option<AnchorTarget>,
    hcenter: Option<AnchorTarget>,
    top: Option<AnchorTarget>,
    bottom: Option<AnchorTarget>,
    vcenter: Option<AnchorTarget>,
    baseline: Option<AnchorTarget>,
}

/// Coordinate of one anchor line in the item's parent coordinate space.
fn line_coord(
    arena: &ItemArena,
    item: ItemId,
    target: AnchorTarget,
    line: AnchorLine,
) -> Option<f32> {
    let parent = arena.parent(item)?;
    let tid = target.item_id(parent);
    if !arena.contains(tid) {
        return None;
    }
    let line = target.line_for(line);
    if target.is_parent() {
        let p = arena.get(tid)?;
        return Some(match line {
            AnchorLine::Left => 0.0,
            AnchorLine::Right => p.width(),
            AnchorLine::HorizontalCenter => p.width() * 0.5,
            AnchorLine::Top => 0.0,
            AnchorLine::Bottom => p.height(),
            AnchorLine::VerticalCenter => p.height() * 0.5,
            AnchorLine::Baseline => p.baseline,
        });
    }
    let t = arena.get(tid)?;
    Some(match line {
        AnchorLine::Left => t.x(),
        AnchorLine::Right => t.x() + t.width(),
        AnchorLine::HorizontalCenter => t.x() + t.width() * 0.5,
        AnchorLine::Top => t.y(),
        AnchorLine::Bottom => t.y() + t.height(),
        AnchorLine::VerticalCenter => t.y() + t.height() * 0.5,
        AnchorLine::Baseline => t.y() + t.baseline,
    })
}

fn resolve_horizontal(
    arena: &ItemArena,
    item: ItemId,
    anchors: &Anchors,
    eff: &EffLines,
) -> (Option<f32>, Option<f32>) {
    let left_coord = eff.left.and_then(|t| {
        line_coord(arena, item, t, AnchorLine::Left)
            .map(|c| c + anchors.effective_left_margin() + anchors.left_offset)
    });
    let right_coord = eff.right.and_then(|t| {
        line_coord(arena, item, t, AnchorLine::Right)
            .map(|c| c - anchors.effective_right_margin() + anchors.right_offset)
    });
    let hc_coord = eff.hcenter.and_then(|t| {
        line_coord(arena, item, t, AnchorLine::HorizontalCenter)
            .map(|c| c + anchors.horizontal_center_offset)
    });
    let Some(node) = arena.get(item) else {
        return (None, None);
    };
    let cur_w = node.width();
    // Precedence: left+right stretch > center > single edge.
    if let (Some(l), Some(r)) = (left_coord, right_coord) {
        return (Some(l), Some((r - l).max(0.0)));
    }
    if let Some(c) = hc_coord {
        return (Some(c - cur_w * 0.5), None);
    }
    if let Some(l) = left_coord {
        return (Some(l), None);
    }
    if let Some(r) = right_coord {
        return (Some(r - cur_w), None);
    }
    (None, None)
}

fn resolve_vertical(
    arena: &ItemArena,
    item: ItemId,
    anchors: &Anchors,
    eff: &EffLines,
) -> (Option<f32>, Option<f32>) {
    let top_coord = eff.top.and_then(|t| {
        line_coord(arena, item, t, AnchorLine::Top)
            .map(|c| c + anchors.effective_top_margin() + anchors.top_offset)
    });
    let bottom_coord = eff.bottom.and_then(|t| {
        line_coord(arena, item, t, AnchorLine::Bottom)
            .map(|c| c - anchors.effective_bottom_margin() + anchors.bottom_offset)
    });
    let vc_coord = eff.vcenter.and_then(|t| {
        line_coord(arena, item, t, AnchorLine::VerticalCenter)
            .map(|c| c + anchors.vertical_center_offset)
    });
    let baseline_coord = eff.baseline.and_then(|t| {
        line_coord(arena, item, t, AnchorLine::Baseline).map(|c| c + anchors.baseline_offset)
    });
    let Some(node) = arena.get(item) else {
        return (None, None);
    };
    let cur_h = node.height();
    let own_baseline = node.baseline;

    // Precedence: top+bottom stretch > verticalCenter > baseline > edge.
    if let (Some(t), Some(b)) = (top_coord, bottom_coord) {
        return (Some(t), Some((b - t).max(0.0)));
    }
    if let Some(c) = vc_coord {
        return (Some(c - cur_h * 0.5), None);
    }
    if let Some(base) = baseline_coord {
        return (Some(base - own_baseline), None);
    }
    if let Some(t) = top_coord {
        return (Some(t), None);
    }
    if let Some(b) = bottom_coord {
        return (Some(b - cur_h), None);
    }
    (None, None)
}

fn effective_lines(
    anchors: &Anchors,
    disabled: &BTreeSet<(ItemId, AnchorLine)>,
    id: ItemId,
) -> EffLines {
    let usable = |line: AnchorLine| !disabled.contains(&(id, line));
    let fill = anchors.fill.filter(|_| {
        usable(AnchorLine::Left)
            || usable(AnchorLine::Right)
            || usable(AnchorLine::Top)
            || usable(AnchorLine::Bottom)
    });
    let center = anchors.center_in.filter(|_| {
        usable(AnchorLine::HorizontalCenter) || usable(AnchorLine::VerticalCenter)
    });
    let pick = |explicit: Option<AnchorTarget>, line: AnchorLine, fallback: Option<AnchorTarget>| {
        if !usable(line) {
            None
        } else {
            explicit.or(fallback)
        }
    };
    EffLines {
        left: pick(anchors.left, AnchorLine::Left, fill),
        right: pick(anchors.right, AnchorLine::Right, fill),
        hcenter: pick(anchors.horizontal_center, AnchorLine::HorizontalCenter, center),
        top: pick(anchors.top, AnchorLine::Top, fill),
        bottom: pick(anchors.bottom, AnchorLine::Bottom, fill),
        vcenter: pick(anchors.vertical_center, AnchorLine::VerticalCenter, center),
        baseline: pick(anchors.baseline, AnchorLine::Baseline, None),
    }
}

/// Resolve all anchors in `arena` and update item geometry.
///
/// The pass is bounded by [`MAX_ANCHOR_PASSES`]. Conflicts, invalid targets
/// and dependency loops are reported in the returned [`AnchorReport`] and the
/// offending lines are skipped. Children of positioners/layouts are ignored
/// because the layout owns their geometry (as in QtQuick).
pub fn resolve_anchors(arena: &mut ItemArena) -> AnchorReport {
    let mut report = AnchorReport::default();

    let mut ids: Vec<ItemId> = arena.ids();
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
    ids.sort_by_key(|&id| (depth(arena, id), id.0));

    // --- validation & conflict diagnostics ---
    let mut disabled: BTreeSet<(ItemId, AnchorLine)> = BTreeSet::new();

    for &id in &ids {
        let Some(item) = arena.get(id) else { continue };
        let anchors = item.anchors.clone();
        if !anchors.has_any() {
            continue;
        }
        let Some(parent) = arena.parent(id) else {
            continue;
        };
        let Some(parent_item) = arena.get(parent) else {
            continue;
        };
        if is_layout_container(&parent_item.type_name()) {
            // Layout owns child geometry; anchors are ignored.
            continue;
        }

        // Fill/centerIn conflicts with explicit lines on the same axis.
        let mut conflict_h = false;
        let mut conflict_v = false;
        if anchors.fill.is_some() {
            if anchors.left.is_some() || anchors.right.is_some() {
                conflict_h = true;
            }
            if anchors.top.is_some() || anchors.bottom.is_some() {
                conflict_v = true;
            }
        }
        if anchors.center_in.is_some() {
            if anchors.horizontal_center.is_some() {
                conflict_h = true;
            }
            if anchors.vertical_center.is_some() {
                conflict_v = true;
            }
        }
        let eff_hc = anchors.horizontal_center.is_some() || anchors.center_in.is_some();
        let eff_l = anchors.left.is_some() || anchors.fill.is_some();
        let eff_r = anchors.right.is_some() || anchors.fill.is_some();
        if eff_hc && (eff_l || eff_r) {
            conflict_h = true;
        }
        let eff_vc = anchors.vertical_center.is_some() || anchors.center_in.is_some();
        let eff_t = anchors.top.is_some() || anchors.fill.is_some();
        let eff_b = anchors.bottom.is_some() || anchors.fill.is_some();
        if eff_vc && (eff_t || eff_b) {
            conflict_v = true;
        }
        if anchors.baseline.is_some() && (eff_t || eff_b || eff_vc) {
            conflict_v = true;
        }
        if conflict_h {
            report.diagnostics.push(AnchorProblem::Conflict {
                item: id,
                horizontal: true,
            });
        }
        if conflict_v {
            report.diagnostics.push(AnchorProblem::Conflict {
                item: id,
                horizontal: false,
            });
        }

        // Validate each target. Individual lines get their own disabled flag.
        let fill = anchors.fill;
        let center = anchors.center_in;
        let mut validate = |line: AnchorLine, target: Option<AnchorTarget>| {
            if let Some(t) = target {
                if !is_valid_target(arena, id, t) {
                    report.diagnostics.push(AnchorProblem::InvalidTarget {
                        item: id,
                        line,
                        target: t,
                    });
                    disabled.insert((id, line));
                }
            }
        };
        validate(AnchorLine::Left, anchors.left.or(fill));
        validate(AnchorLine::Right, anchors.right.or(fill));
        validate(AnchorLine::Top, anchors.top.or(fill));
        validate(AnchorLine::Bottom, anchors.bottom.or(fill));
        validate(AnchorLine::HorizontalCenter, anchors.horizontal_center.or(center));
        validate(AnchorLine::VerticalCenter, anchors.vertical_center.or(center));
        validate(AnchorLine::Baseline, anchors.baseline);
    }

    // --- dependency cycle detection ---
    #[derive(Clone, Copy, PartialEq)]
    enum Mark {
        White,
        Gray,
        Black,
    }
    let mut marks: BTreeMap<ItemId, Mark> = ids.iter().map(|&id| (id, Mark::White)).collect();

    fn visit(
        arena: &ItemArena,
        id: ItemId,
        marks: &mut BTreeMap<ItemId, Mark>,
        disabled: &mut BTreeSet<(ItemId, AnchorLine)>,
        diagnostics: &mut Vec<AnchorProblem>,
    ) {
        if let Some(m) = marks.get(&id) {
            if *m != Mark::White {
                return;
            }
        }
        marks.insert(id, Mark::Gray);
        if let Some(item) = arena.get(id) {
            let anchors = item.anchors.clone();
            let eff = effective_lines(&anchors, disabled, id);
            let pairs = [
                (AnchorLine::Left, eff.left),
                (AnchorLine::Right, eff.right),
                (AnchorLine::HorizontalCenter, eff.hcenter),
                (AnchorLine::Top, eff.top),
                (AnchorLine::Bottom, eff.bottom),
                (AnchorLine::VerticalCenter, eff.vcenter),
                (AnchorLine::Baseline, eff.baseline),
            ];
            for (line, target) in pairs {
                let Some(target) = target else {
                    continue;
                };
                if target.is_parent() {
                    continue;
                }
                let target_id = target.item_id(id);
                let Some(parent) = arena.parent(id) else {
                    continue;
                };
                if target_id == parent {
                    continue;
                }
                match marks.get(&target_id).copied() {
                    Some(Mark::Gray) => {
                        diagnostics.push(AnchorProblem::Cycle {
                            item: id,
                            target: target_id,
                            line,
                        });
                        disabled.insert((id, line));
                    }
                    Some(Mark::Black) => {}
                    _ => visit(arena, target_id, marks, disabled, diagnostics),
                }
            }
        }
        marks.insert(id, Mark::Black);
    }

    for &id in &ids {
        if marks.get(&id).copied() == Some(Mark::White) {
            visit(arena, id, &mut marks, &mut disabled, &mut report.diagnostics);
        }
    }

    // --- iterative bounded resolution ---
    let mut any_changed = false;
    for pass in 0..MAX_ANCHOR_PASSES {
        let mut pass_changed = false;
        report.passes = pass + 1;
        for &id in &ids {
            let Some(node) = arena.get(id) else { continue };
            let anchors = node.anchors.clone();
            if !anchors.has_any() {
                continue;
            }
            let Some(parent) = arena.parent(id) else {
                continue;
            };
            let Some(parent_item) = arena.get(parent) else {
                continue;
            };
            if is_layout_container(&parent_item.type_name()) {
                continue;
            }
            let eff = effective_lines(&anchors, &disabled, id);
            let (new_x, new_w) = resolve_horizontal(arena, id, &anchors, &eff);
            let (new_y, new_h) = resolve_vertical(arena, id, &anchors, &eff);
            if new_x.is_none() && new_w.is_none() && new_y.is_none() && new_h.is_none() {
                continue;
            }
            if arena.set_geometry_computed(id, new_x, new_y, new_w, new_h) {
                pass_changed = true;
                any_changed = true;
            }
        }
        if !pass_changed {
            break;
        }
        if pass + 1 == MAX_ANCHOR_PASSES {
            for &id in &ids {
                if let Some(item) = arena.get(id) {
                    if item.anchors.has_any() {
                        report
                            .diagnostics
                            .push(AnchorProblem::Unstable { item: id });
                    }
                }
            }
        }
    }
    report.changed = any_changed;
    report
}
