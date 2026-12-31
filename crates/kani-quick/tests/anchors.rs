use kani_quick::{
    AnchorLine, AnchorProblem, AnchorTarget, ItemArena, Margins, resolve_anchors, resolve_tree,
};

fn rect(arena: &mut ItemArena, parent: Option<kani_quick::ItemId>, x: f32, y: f32, w: f32, h: f32) -> kani_quick::ItemId {
    let id = arena.create(parent, "Rectangle");
    arena.set_x(id, x);
    arena.set_y(id, y);
    arena.set_width(id, w);
    arena.set_height(id, h);
    id
}

fn approx(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-3
}

#[test]
fn bar_anchors_left_right_top_with_margins() {
    let mut arena = ItemArena::new();
    let screen = rect(&mut arena, None, 0.0, 0.0, 1920.0, 40.0);
    let bar = rect(&mut arena, Some(screen), 0.0, 0.0, 0.0, 32.0);
    {
        let anchors = &mut arena.item_mut(bar).unwrap().anchors;
        anchors.set_left(AnchorTarget::Parent);
        anchors.set_right(AnchorTarget::Parent);
        anchors.set_top(AnchorTarget::Parent);
        anchors.margins = Margins::new(10.0, 4.0, 10.0, 0.0);
    }
    let report = resolve_anchors(&mut arena);
    assert!(!report.has_problems(), "{:?}", report.diagnostics);
    let item = arena.get(bar).unwrap();
    assert!(approx(item.x(), 10.0));
    assert!(approx(item.y(), 4.0));
    assert!(approx(item.width(), 1900.0));
    assert!(approx(item.height(), 32.0));
}

#[test]
fn dock_anchors_right_top_bottom_with_margins_and_size() {
    let mut arena = ItemArena::new();
    let screen = rect(&mut arena, None, 0.0, 0.0, 1920.0, 1080.0);
    let dock = rect(&mut arena, Some(screen), 0.0, 0.0, 60.0, 0.0);
    {
        let anchors = &mut arena.item_mut(dock).unwrap().anchors;
        anchors.set_right(AnchorTarget::Parent);
        anchors.set_top(AnchorTarget::Parent);
        anchors.set_bottom(AnchorTarget::Parent);
        anchors.margins = Margins::new(0.0, 8.0, 8.0, 8.0);
    }
    let report = resolve_anchors(&mut arena);
    assert!(!report.has_problems());
    let item = arena.get(dock).unwrap();
    assert!(approx(item.x(), 1852.0));
    assert!(approx(item.y(), 8.0));
    assert!(approx(item.width(), 60.0));
    assert!(approx(item.height(), 1064.0));
}

#[test]
fn centered_popup_with_center_in_and_offsets() {
    let mut arena = ItemArena::new();
    let screen = rect(&mut arena, None, 0.0, 0.0, 800.0, 600.0);
    let popup = rect(&mut arena, Some(screen), 0.0, 0.0, 300.0, 200.0);
    {
        let anchors = &mut arena.item_mut(popup).unwrap().anchors;
        anchors.set_center_in(AnchorTarget::Parent);
        anchors.horizontal_center_offset = 10.0;
        anchors.vertical_center_offset = -5.0;
    }
    let report = resolve_anchors(&mut arena);
    assert!(!report.has_problems());
    let item = arena.get(popup).unwrap();
    assert!(approx(item.x(), 260.0));
    assert!(approx(item.y(), 195.0));
    assert!(approx(item.width(), 300.0));
    assert!(approx(item.height(), 200.0));
}

#[test]
fn fill_with_margins_and_offsets() {
    let mut arena = ItemArena::new();
    let screen = rect(&mut arena, None, 0.0, 0.0, 800.0, 600.0);
    let child = rect(&mut arena, Some(screen), 0.0, 0.0, 0.0, 0.0);
    {
        let anchors = &mut arena.item_mut(child).unwrap().anchors;
        anchors.set_fill(AnchorTarget::Parent);
        anchors.margins = Margins::new(5.0, 10.0, 15.0, 20.0);
    }
    let report = resolve_anchors(&mut arena);
    assert!(!report.has_problems());
    let item = arena.get(child).unwrap();
    assert!(approx(item.x(), 5.0));
    assert!(approx(item.y(), 10.0));
    assert!(approx(item.width(), 780.0));
    assert!(approx(item.height(), 570.0));

    // Per-edge margins override `margins`; offsets shift edges.
    {
        let anchors = &mut arena.item_mut(child).unwrap().anchors;
        anchors.left_margin = Some(0.0);
        anchors.right_offset = 10.0;
        anchors.top_offset = 5.0;
    }
    let _ = resolve_anchors(&mut arena);
    let item = arena.get(child).unwrap();
    assert!(approx(item.x(), 0.0));
    assert!(approx(item.width(), 800.0 - 15.0 + 10.0));
    assert!(approx(item.y(), 15.0));
    assert!(approx(item.height(), 600.0 - (10.0 + 5.0) - 20.0));
}

#[test]
fn resizing_parent_recomputes_anchored_children() {
    let mut arena = ItemArena::new();
    let screen = rect(&mut arena, None, 0.0, 0.0, 800.0, 600.0);
    let child = rect(&mut arena, Some(screen), 0.0, 0.0, 0.0, 0.0);
    arena
        .item_mut(child)
        .unwrap()
        .anchors
        .set_fill(AnchorTarget::Parent);
    let _ = resolve_anchors(&mut arena);
    assert!(approx(arena.get(child).unwrap().width(), 800.0));

    arena.set_width(screen, 1280.0);
    arena.set_height(screen, 720.0);
    let report = resolve_anchors(&mut arena);
    assert!(report.changed);
    let item = arena.get(child).unwrap();
    assert!(approx(item.width(), 1280.0));
    assert!(approx(item.height(), 720.0));
}

#[test]
fn sibling_anchors_and_offsets() {
    let mut arena = ItemArena::new();
    let root = rect(&mut arena, None, 0.0, 0.0, 500.0, 300.0);
    let a = rect(&mut arena, Some(root), 10.0, 20.0, 100.0, 40.0);
    let b = rect(&mut arena, Some(root), 0.0, 0.0, 50.0, 30.0);
    {
        let anchors = &mut arena.item_mut(b).unwrap().anchors;
        anchors.set_anchor_to_line(AnchorLine::Left, AnchorTarget::Item(a), AnchorLine::Right);
        anchors.left_offset = 5.0;
        anchors.set_top(AnchorTarget::Item(a));
        anchors.top_margin = Some(3.0);
    }
    let report = resolve_anchors(&mut arena);
    assert!(!report.has_problems());
    let item = arena.get(b).unwrap();
    assert!(approx(item.x(), 115.0));
    assert!(approx(item.y(), 23.0));

    // right/bottom align with the sibling's right/bottom edges.
    {
        let anchors = &mut arena.item_mut(b).unwrap().anchors;
        anchors.clear_left();
        anchors.clear_top();
        anchors.set_right(AnchorTarget::Item(a));
        anchors.set_bottom(AnchorTarget::Item(a));
    }
    let _ = resolve_anchors(&mut arena);
    let item = arena.get(b).unwrap();
    assert!(approx(item.x(), 110.0 - 50.0));
    assert!(approx(item.y(), 60.0 - 30.0));
}

#[test]
fn baseline_anchor_aligns_text_baselines() {
    let mut arena = ItemArena::new();
    let root = rect(&mut arena, None, 0.0, 0.0, 400.0, 100.0);
    arena.set_baseline(root, 30.0);
    let label = rect(&mut arena, Some(root), 0.0, 0.0, 100.0, 20.0);
    arena.set_baseline(label, 15.0);
    {
        let anchors = &mut arena.item_mut(label).unwrap().anchors;
        anchors.set_baseline(AnchorTarget::Parent);
        anchors.baseline_offset = 2.0;
    }
    let _ = resolve_anchors(&mut arena);
    let item = arena.get(label).unwrap();
    assert!(approx(item.y(), 30.0 + 2.0 - 15.0));
}

#[test]
fn conflicting_anchors_report_diagnostics_and_resolve_deterministically() {
    let mut arena = ItemArena::new();
    let root = rect(&mut arena, None, 0.0, 0.0, 400.0, 300.0);
    let child = rect(&mut arena, Some(root), 0.0, 0.0, 100.0, 50.0);
    {
        let anchors = &mut arena.item_mut(child).unwrap().anchors;
        anchors.set_left(AnchorTarget::Parent);
        anchors.set_horizontal_center(AnchorTarget::Parent);
        anchors.set_top(AnchorTarget::Parent);
        anchors.set_vertical_center(AnchorTarget::Parent);
    }
    let report = resolve_anchors(&mut arena);
    assert!(report.diagnostics.iter().any(|d| matches!(
        d,
        AnchorProblem::Conflict { item, horizontal: true } if *item == child
    )));
    assert!(report.diagnostics.iter().any(|d| matches!(
        d,
        AnchorProblem::Conflict { item, horizontal: false } if *item == child
    )));
    let item = arena.get(child).unwrap();
    // Center wins over a single edge; width/height stay 100x50.
    assert!(approx(item.x(), 150.0));
    assert!(approx(item.y(), 125.0));
    assert!(approx(item.width(), 100.0));
    assert!(approx(item.height(), 50.0));

    // fill + explicit edge conflict is diagnosed too.
    let other = rect(&mut arena, Some(root), 0.0, 0.0, 0.0, 0.0);
    {
        let anchors = &mut arena.item_mut(other).unwrap().anchors;
        anchors.set_fill(AnchorTarget::Parent);
        anchors.set_left(AnchorTarget::Parent);
    }
    let report = resolve_anchors(&mut arena);
    assert!(report.has_problems());
}

#[test]
fn invalid_targets_are_reported_and_ignored() {
    let mut arena = ItemArena::new();
    let root = rect(&mut arena, None, 0.0, 0.0, 400.0, 300.0);
    let holder = rect(&mut arena, Some(root), 0.0, 0.0, 100.0, 100.0);
    let child = rect(&mut arena, Some(holder), 0.0, 0.0, 50.0, 50.0);
    let other = rect(&mut arena, Some(root), 200.0, 0.0, 50.0, 50.0);
    {
        let anchors = &mut arena.item_mut(child).unwrap().anchors;
        anchors.set_left(AnchorTarget::Item(other)); // not a sibling
        anchors.set_top(AnchorTarget::Item(child)); // self
    }
    let report = resolve_anchors(&mut arena);
    let invalid = report
        .diagnostics
        .iter()
        .filter(|d| matches!(d, AnchorProblem::InvalidTarget { item, .. } if *item == child))
        .count();
    assert_eq!(invalid, 2);
    let item = arena.get(child).unwrap();
    assert_eq!(item.x(), 0.0);
    assert_eq!(item.y(), 0.0);
}

#[test]
fn cycles_are_detected_and_resolution_terminates() {
    let mut arena = ItemArena::new();
    let root = rect(&mut arena, None, 0.0, 0.0, 400.0, 300.0);
    let a = rect(&mut arena, Some(root), 10.0, 0.0, 50.0, 50.0);
    let b = rect(&mut arena, Some(root), 100.0, 0.0, 50.0, 50.0);
    {
        let anchors = &mut arena.item_mut(a).unwrap().anchors;
        anchors.set_left(AnchorTarget::Item(b));
    }
    {
        let anchors = &mut arena.item_mut(b).unwrap().anchors;
        anchors.set_left(AnchorTarget::Item(a));
    }
    let report = resolve_anchors(&mut arena);
    assert!(report
        .diagnostics
        .iter()
        .any(|d| matches!(d, AnchorProblem::Cycle { .. })));
    assert!(report.passes <= kani_quick::anchors::MAX_ANCHOR_PASSES);
    // One edge was dropped, so geometry settles without hanging.
    let item_a = arena.get(a).unwrap();
    assert!(item_a.x().is_finite());
}

#[test]
fn parent_change_propagates_through_anchor_chain_in_bounded_passes() {
    let mut arena = ItemArena::new();
    let root = rect(&mut arena, None, 0.0, 0.0, 500.0, 100.0);
    let left = rect(&mut arena, Some(root), 0.0, 0.0, 100.0, 40.0);
    {
        let a = &mut arena.item_mut(left).unwrap().anchors;
        a.set_left(AnchorTarget::Parent);
        a.set_vertical_center(AnchorTarget::Parent);
    }
    let right = rect(&mut arena, Some(root), 0.0, 0.0, 100.0, 40.0);
    {
        let a = &mut arena.item_mut(right).unwrap().anchors;
        a.set_anchor_to_line(AnchorLine::Left, AnchorTarget::Item(left), AnchorLine::Right);
        a.left_margin = Some(20.0);
        a.set_anchor_to_line(
            AnchorLine::VerticalCenter,
            AnchorTarget::Item(left),
            AnchorLine::VerticalCenter,
        );
    }
    let report = resolve_anchors(&mut arena);
    assert!(!report.has_problems(), "{:?}", report.diagnostics);
    assert!(approx(arena.get(left).unwrap().x(), 0.0));
    assert!(approx(arena.get(left).unwrap().y(), 30.0));
    assert!(approx(arena.get(right).unwrap().x(), 120.0));
    assert!(approx(arena.get(right).unwrap().y(), 30.0));
}

#[test]
fn anchors_are_ignored_for_layout_children() {
    let mut arena = ItemArena::new();
    let row = arena.create(None, "RowLayout");
    arena.set_size(row, 200.0, 50.0);
    let child = rect(&mut arena, Some(row), 33.0, 22.0, 40.0, 20.0);
    arena
        .item_mut(child)
        .unwrap()
        .anchors
        .set_fill(AnchorTarget::Parent);
    let report = resolve_tree(&mut arena);
    assert!(report.anchor_diagnostics.is_empty());
    // RowLayout positions the child at the start; anchors did not stretch it.
    let item = arena.get(child).unwrap();
    assert!(approx(item.x(), 0.0));
    assert!(approx(item.width(), 40.0));
}

#[test]
fn dirty_flags_are_cleared_after_resolve_tree() {
    let mut arena = ItemArena::new();
    let root = rect(&mut arena, None, 0.0, 0.0, 400.0, 300.0);
    let child = rect(&mut arena, Some(root), 0.0, 0.0, 100.0, 50.0);
    arena
        .item_mut(child)
        .unwrap()
        .anchors
        .set_right(AnchorTarget::Parent);
    let _ = resolve_tree(&mut arena);
    assert_eq!(arena.dirty_count(), 0);
    assert!(!arena.is_dirty(root));
    assert!(!arena.is_dirty(child));
}
