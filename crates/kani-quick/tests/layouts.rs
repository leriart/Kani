use kani_quick::{
    Alignment, FlowDirection, ItemArena, ItemId, Padding, resolve_layouts,
    resolve_tree,
};

fn approx(a: f32, b: f32) -> bool {
    (a - b).abs() < 1e-3
}

fn sized(arena: &mut ItemArena, parent: Option<ItemId>, w: f32, h: f32) -> ItemId {
    let id = arena.create(parent, "Rectangle");
    arena.set_width(id, w);
    arena.set_height(id, h);
    id
}

fn with_implicit(arena: &mut ItemArena, parent: Option<ItemId>, w: f32, h: f32) -> ItemId {
    let id = arena.create(parent, "Rectangle");
    arena.set_implicit_size(id, w, h);
    id
}

#[test]
fn row_positioner_spacing_padding_and_implicit_size() {
    let mut arena = ItemArena::new();
    let row = arena.create(None, "Row");
    {
        let params = &mut arena.item_mut(row).unwrap().layout_params;
        params.spacing = 10.0;
        params.padding = Padding::new(5.0, 4.0, 6.0, 8.0);
    }
    let a = sized(&mut arena, Some(row), 40.0, 20.0);
    let b = sized(&mut arena, Some(row), 60.0, 30.0);
    let c = sized(&mut arena, Some(row), 20.0, 10.0);
    let report = resolve_layouts(&mut arena);
    assert!(report.changed);
    assert!(approx(arena.get(a).unwrap().x(), 5.0));
    assert!(approx(arena.get(b).unwrap().x(), 5.0 + 40.0 + 10.0));
    assert!(approx(arena.get(c).unwrap().x(), 5.0 + 40.0 + 10.0 + 60.0 + 10.0));
    // Row does not resize or move along the cross axis.
    assert!(approx(arena.get(b).unwrap().y(), 0.0));
    assert!(approx(arena.get(b).unwrap().width(), 60.0));
    let row_item = arena.get(row).unwrap();
    assert!(approx(row_item.implicit_width(), 5.0 + 40.0 + 10.0 + 60.0 + 10.0 + 20.0 + 6.0));
    assert!(approx(row_item.implicit_height(), 4.0 + 30.0 + 8.0));
}

#[test]
fn column_positioner_spacing_and_implicit_size() {
    let mut arena = ItemArena::new();
    let col = arena.create(None, "Column");
    arena.item_mut(col).unwrap().layout_params.spacing = 5.0;
    let a = sized(&mut arena, Some(col), 50.0, 20.0);
    let b = sized(&mut arena, Some(col), 70.0, 30.0);
    let _ = resolve_layouts(&mut arena);
    assert!(approx(arena.get(a).unwrap().y(), 0.0));
    assert!(approx(arena.get(b).unwrap().y(), 25.0));
    assert!(approx(arena.get(col).unwrap().implicit_width(), 70.0));
    assert!(approx(arena.get(col).unwrap().implicit_height(), 55.0));
}

#[test]
fn grid_positioner_columns_and_row_heights() {
    let mut arena = ItemArena::new();
    let grid = arena.create(None, "Grid");
    {
        let params = &mut arena.item_mut(grid).unwrap().layout_params;
        params.columns = 2;
        params.spacing = 4.0;
    }
    let a = sized(&mut arena, Some(grid), 40.0, 10.0);
    let b = sized(&mut arena, Some(grid), 60.0, 20.0);
    let c = sized(&mut arena, Some(grid), 30.0, 30.0);
    let _ = resolve_layouts(&mut arena);
    // Column 0 width = max(40, 30) = 40; column 1 width = max(60) = 60.
    // Row 0 height = max(10, 20) = 20; row 1 height = max(30) = 30.
    assert!(approx(arena.get(a).unwrap().x(), 0.0));
    assert!(approx(arena.get(a).unwrap().y(), 0.0));
    assert!(approx(arena.get(b).unwrap().x(), 44.0));
    assert!(approx(arena.get(b).unwrap().y(), 0.0));
    assert!(approx(arena.get(c).unwrap().x(), 0.0));
    assert!(approx(arena.get(c).unwrap().y(), 24.0));
    assert!(approx(arena.get(grid).unwrap().implicit_width(), 40.0 + 4.0 + 60.0));
    assert!(approx(arena.get(grid).unwrap().implicit_height(), 20.0 + 4.0 + 30.0));
}

#[test]
fn grid_positioner_top_to_bottom_flow_and_rows() {
    let mut arena = ItemArena::new();
    let grid = arena.create(None, "Grid");
    {
        let params = &mut arena.item_mut(grid).unwrap().layout_params;
        params.flow = FlowDirection::TopToBottom;
        params.rows = 2;
        params.spacing = 5.0;
    }
    let a = sized(&mut arena, Some(grid), 20.0, 10.0);
    let b = sized(&mut arena, Some(grid), 20.0, 15.0);
    let c = sized(&mut arena, Some(grid), 20.0, 10.0);
    let _ = resolve_layouts(&mut arena);
    assert!(approx(arena.get(a).unwrap().y(), 0.0));
    assert!(approx(arena.get(b).unwrap().y(), 15.0));
    assert!(approx(arena.get(c).unwrap().x(), 25.0));
    assert!(approx(arena.get(c).unwrap().y(), 0.0));
}

#[test]
fn flow_positioner_wraps_at_container_width() {
    let mut arena = ItemArena::new();
    let flow = arena.create(None, "Flow");
    arena.set_width(flow, 200.0);
    arena.item_mut(flow).unwrap().layout_params.spacing = 10.0;
    let a = sized(&mut arena, Some(flow), 80.0, 20.0);
    let b = sized(&mut arena, Some(flow), 80.0, 20.0);
    let c = sized(&mut arena, Some(flow), 80.0, 30.0);
    let _ = resolve_layouts(&mut arena);
    assert!(approx(arena.get(a).unwrap().x(), 0.0));
    assert!(approx(arena.get(b).unwrap().x(), 90.0));
    assert!(approx(arena.get(c).unwrap().x(), 0.0));
    assert!(approx(arena.get(c).unwrap().y(), 30.0)); // row height 20 + spacing 10
    let item = arena.get(flow).unwrap();
    assert!(approx(item.implicit_width(), 170.0));
    assert!(approx(item.implicit_height(), 20.0 + 10.0 + 30.0));
}

#[test]
fn flow_positioner_top_to_bottom_wraps_at_height() {
    let mut arena = ItemArena::new();
    let flow = arena.create(None, "Flow");
    arena.set_height(flow, 100.0);
    {
        let params = &mut arena.item_mut(flow).unwrap().layout_params;
        params.flow = FlowDirection::TopToBottom;
        params.spacing = 5.0;
    }
    let a = sized(&mut arena, Some(flow), 30.0, 60.0);
    let b = sized(&mut arena, Some(flow), 40.0, 60.0);
    let _ = resolve_layouts(&mut arena);
    assert!(approx(arena.get(a).unwrap().x(), 0.0));
    assert!(approx(arena.get(a).unwrap().y(), 0.0));
    assert!(approx(arena.get(b).unwrap().x(), 35.0));
    assert!(approx(arena.get(b).unwrap().y(), 0.0));
    assert!(approx(arena.get(flow).unwrap().implicit_width(), 75.0));
    assert!(approx(arena.get(flow).unwrap().implicit_height(), 60.0));
}

#[test]
fn row_layout_fill_width_shares_extra_space() {
    let mut arena = ItemArena::new();
    let row = arena.create(None, "RowLayout");
    arena.set_size(row, 300.0, 40.0);
    arena.item_mut(row).unwrap().layout_params.spacing = 10.0;
    let fixed = with_implicit(&mut arena, Some(row), 80.0, 20.0);
    let fill = with_implicit(&mut arena, Some(row), 100.0, 20.0);
    arena.item_mut(fill).unwrap().layout.fill_width = true;
    let _ = resolve_layouts(&mut arena);
    assert!(approx(arena.get(fixed).unwrap().width(), 80.0));
    assert!(approx(arena.get(fill).unwrap().width(), 210.0));
    assert!(approx(arena.get(fixed).unwrap().x(), 0.0));
    assert!(approx(arena.get(fill).unwrap().x(), 90.0));
    // Default cross-axis alignment centers 20px children in the 40px layout.
    assert!(approx(arena.get(fixed).unwrap().y(), 10.0));
    assert!(approx(arena.get(fill).unwrap().y(), 10.0));
    // Implicit width reflects preferred sizes, not the stretched fill.
    assert!(approx(arena.get(row).unwrap().implicit_width(), 80.0 + 10.0 + 100.0));
}

#[test]
fn multiple_fill_children_share_extra_proportionally_to_preferred() {
    let mut arena = ItemArena::new();
    let row = arena.create(None, "RowLayout");
    arena.set_size(row, 300.0, 20.0);
    let a = with_implicit(&mut arena, Some(row), 100.0, 20.0);
    let b = with_implicit(&mut arena, Some(row), 50.0, 20.0);
    arena.item_mut(a).unwrap().layout.fill_width = true;
    arena.item_mut(b).unwrap().layout.fill_width = true;
    let _ = resolve_layouts(&mut arena);
    // extra = 150 split 2:1 -> a = 100 + 100 = 200, b = 50 + 50 = 100.
    assert!(approx(arena.get(a).unwrap().width(), 200.0));
    assert!(approx(arena.get(b).unwrap().width(), 100.0));
    assert!(approx(arena.get(b).unwrap().x(), 200.0));
}

#[test]
fn layout_preferred_min_max_and_shrink() {
    let mut arena = ItemArena::new();
    let row = arena.create(None, "RowLayout");
    arena.set_size(row, 300.0, 40.0);
    let fixed = with_implicit(&mut arena, Some(row), 80.0, 20.0);
    let fill = with_implicit(&mut arena, Some(row), 50.0, 20.0);
    {
        let att = &mut arena.item_mut(fill).unwrap().layout;
        att.fill_width = true;
        att.preferred_width = Some(60.0);
        att.maximum_width = Some(150.0);
    }
    let _ = resolve_layouts(&mut arena);
    assert!(approx(arena.get(fixed).unwrap().width(), 80.0));
    // pref 60 + extra 160 clamps at max 150, leftover unused.
    assert!(approx(arena.get(fill).unwrap().width(), 150.0));

    // Shrinking: container 100, two children prefer 80 with min 0.
    let row2 = arena.create(None, "RowLayout");
    arena.set_size(row2, 100.0, 20.0);
    let x = with_implicit(&mut arena, Some(row2), 80.0, 20.0);
    let y = with_implicit(&mut arena, Some(row2), 80.0, 20.0);
    let _ = resolve_layouts(&mut arena);
    assert!(approx(arena.get(x).unwrap().width(), 50.0));
    assert!(approx(arena.get(y).unwrap().width(), 50.0));
    assert!(approx(arena.get(y).unwrap().x(), 50.0));

    // Minimum width stops shrinking and allows overflow.
    arena.item_mut(x).unwrap().layout.minimum_width = Some(70.0);
    arena.item_mut(y).unwrap().layout.minimum_width = Some(70.0);
    let _ = resolve_layouts(&mut arena);
    assert!(approx(arena.get(x).unwrap().width(), 70.0));
    assert!(approx(arena.get(y).unwrap().width(), 70.0));
}

#[test]
fn hidden_children_are_ignored_by_layouts_and_positioners() {
    let mut arena = ItemArena::new();
    let row = arena.create(None, "RowLayout");
    arena.set_size(row, 200.0, 30.0);
    arena.item_mut(row).unwrap().layout_params.spacing = 5.0;
    let a = with_implicit(&mut arena, Some(row), 40.0, 20.0);
    let hidden = with_implicit(&mut arena, Some(row), 80.0, 20.0);
    let c = with_implicit(&mut arena, Some(row), 40.0, 20.0);
    arena.set_visible(hidden, false);
    let _ = resolve_layouts(&mut arena);
    assert!(approx(arena.get(a).unwrap().x(), 0.0));
    assert!(approx(arena.get(c).unwrap().x(), 45.0));
    assert!(approx(arena.get(row).unwrap().implicit_width(), 40.0 + 5.0 + 40.0));

    let flow = arena.create(None, "Flow");
    arena.set_width(flow, 100.0);
    let p = sized(&mut arena, Some(flow), 60.0, 10.0);
    let q = sized(&mut arena, Some(flow), 60.0, 10.0);
    arena.set_visible(q, false);
    let r = sized(&mut arena, Some(flow), 60.0, 10.0);
    let _ = resolve_layouts(&mut arena);
    // p and r each take the full first row? p on row 0, r wraps after p.
    assert!(approx(arena.get(p).unwrap().y(), 0.0));
    assert!(approx(arena.get(r).unwrap().y(), 10.0));
}

#[test]
fn layout_padding_margins_and_alignment() {
    let mut arena = ItemArena::new();
    let row = arena.create(None, "RowLayout");
    arena.set_size(row, 300.0, 100.0);
    {
        let params = &mut arena.item_mut(row).unwrap().layout_params;
        params.spacing = 10.0;
        params.padding = Padding::all(10.0);
    }
    let a = with_implicit(&mut arena, Some(row), 100.0, 40.0);
    arena.item_mut(a).unwrap().layout.margins = Padding::new(5.0, 8.0, 7.0, 4.0);
    arena.item_mut(a).unwrap().layout.alignment = Alignment::TOP.union(Alignment::RIGHT);
    let b = with_implicit(&mut arena, Some(row), 60.0, 40.0);
    arena.item_mut(b).unwrap().layout.fill_height = true;
    let _ = resolve_layouts(&mut arena);
    // Inner width = 280. Margins on a: l5+r7=12, total pref = 112 + 60 + gap10 = 182.
    assert!(approx(arena.get(a).unwrap().width(), 100.0));
    assert!(approx(arena.get(a).unwrap().x(), 10.0 + 5.0));
    // a aligns top-right within its cell: cell content width = 280-10(gap) - margins?
    // It has no fill; aligned within container cross height for vertical: top.
    assert!(approx(arena.get(a).unwrap().y(), 10.0 + 8.0));
    // b fills the inner cross height minus padding; fillHeight stretches.
    assert!(approx(arena.get(b).unwrap().height(), 100.0 - 20.0));
    assert!(approx(arena.get(b).unwrap().y(), 10.0));
    assert!(approx(arena.get(b).unwrap().x(), 10.0 + 5.0 + 100.0 + 7.0 + 10.0));
}

#[test]
fn column_layout_fill_height_and_nested_row_layout() {
    let mut arena = ItemArena::new();
    let column = arena.create(None, "ColumnLayout");
    arena.set_size(column, 200.0, 300.0);
    let header = with_implicit(&mut arena, Some(column), 100.0, 30.0);
    arena.item_mut(header).unwrap().layout.fill_width = true;

    let row = arena.create(Some(column), "RowLayout");
    {
        let att = &mut arena.item_mut(row).unwrap().layout;
        att.fill_width = true;
        att.fill_height = true;
    }
    let left = with_implicit(&mut arena, Some(row), 60.0, 20.0);
    let right = with_implicit(&mut arena, Some(row), 40.0, 20.0);
    arena.item_mut(right).unwrap().layout.fill_width = true;

    let _ = resolve_layouts(&mut arena);

    assert!(approx(arena.get(header).unwrap().width(), 200.0));
    assert!(approx(arena.get(header).unwrap().height(), 30.0));
    assert!(approx(arena.get(header).unwrap().y(), 0.0));
    let row_item = arena.get(row).unwrap();
    assert!(approx(row_item.width(), 200.0));
    assert!(approx(row_item.height(), 270.0));
    assert!(approx(row_item.y(), 30.0));
    // Inner row lays out its children within the assigned 200px width.
    assert!(approx(arena.get(left).unwrap().x(), 0.0));
    assert!(approx(arena.get(left).unwrap().width(), 60.0));
    assert!(approx(arena.get(right).unwrap().x(), 60.0));
    assert!(approx(arena.get(right).unwrap().width(), 140.0));
}

#[test]
fn grid_layout_auto_placement_and_fill() {
    let mut arena = ItemArena::new();
    let grid = arena.create(None, "GridLayout");
    arena.set_size(grid, 300.0, 100.0);
    {
        let params = &mut arena.item_mut(grid).unwrap().layout_params;
        params.columns = 2;
        params.spacing = 10.0;
    }
    let a = with_implicit(&mut arena, Some(grid), 80.0, 30.0);
    let b = with_implicit(&mut arena, Some(grid), 60.0, 30.0);
    let c = with_implicit(&mut arena, Some(grid), 40.0, 40.0);
    arena.item_mut(a).unwrap().layout.fill_width = true;
    arena.item_mut(c).unwrap().layout.fill_width = true;

    let _ = resolve_layouts(&mut arena);

    // Columns: 80 and 60 preferred; extra 300 - 10 gap - 140 = 150 goes to
    // columns containing fillWidth items.
    let a_item = arena.get(a).unwrap();
    let b_item = arena.get(b).unwrap();
    let c_item = arena.get(c).unwrap();
    assert!(approx(a_item.x(), 0.0));
    assert!(approx(a_item.y(), 0.0));
    assert!(approx(b_item.x(), a_item.width() + 10.0));
    assert!(approx(b_item.y(), 0.0));
    assert!(approx(c_item.x(), 0.0));
    assert!(approx(c_item.y(), 40.0));
    assert!(approx(c_item.width(), a_item.width()));
    // Column 0 is the only column with fill items, so it takes all extra space.
    assert!(approx(a_item.width(), 230.0));
    assert!(approx(c_item.width(), 230.0));
    assert!(approx(b_item.width(), 60.0));
    assert!(approx(a_item.width() + b_item.width() + 10.0, 300.0));
}

#[test]
fn grid_layout_spans_rows_columns_and_fill_height() {
    let mut arena = ItemArena::new();
    let grid = arena.create(None, "GridLayout");
    arena.set_size(grid, 200.0, 200.0);
    arena.item_mut(grid).unwrap().layout_params.spacing = 5.0;

    let banner = with_implicit(&mut arena, Some(grid), 100.0, 30.0);
    {
        let att = &mut arena.item_mut(banner).unwrap().layout;
        att.row = Some(0);
        att.column = Some(0);
        att.column_span = 2;
        att.fill_width = true;
    }
    let left = with_implicit(&mut arena, Some(grid), 40.0, 50.0);
    {
        let att = &mut arena.item_mut(left).unwrap().layout;
        att.row = Some(1);
        att.column = Some(0);
        att.row_span = 2;
        att.fill_height = true;
    }
    let right_top = with_implicit(&mut arena, Some(grid), 40.0, 20.0);
    {
        let att = &mut arena.item_mut(right_top).unwrap().layout;
        att.row = Some(1);
        att.column = Some(1);
    }
    let right_bottom = with_implicit(&mut arena, Some(grid), 40.0, 20.0);
    {
        let att = &mut arena.item_mut(right_bottom).unwrap().layout;
        att.row = Some(2);
        att.column = Some(1);
    }

    let _ = resolve_layouts(&mut arena);
    let banner_item = arena.get(banner).unwrap();
    assert!(approx(banner_item.width(), 200.0));
    assert!(approx(banner_item.height(), 30.0));
    assert!(approx(banner_item.x(), 0.0));
    assert!(approx(banner_item.y(), 0.0));

    let left_item = arena.get(left).unwrap();
    let rt_item = arena.get(right_top).unwrap();
    let rb_item = arena.get(right_bottom).unwrap();
    // Column widths: both start at 40, banner span raises them to 47.5, then
    // extra space fills them to 97.5 each (plus 5px gap = 200).
    // Non-fill children are centered in their 97.5px cell.
    assert!(approx(left_item.x(), (97.5 - 40.0) * 0.5));
    assert!(approx(left_item.width(), 40.0));
    assert!(approx(rt_item.x(), 97.5 + 5.0 + (97.5 - 40.0) * 0.5));
    // Row 0 is 30; rows 1 and 2 stretch to 80 via left fillHeight (plus gaps).
    assert!(approx(left_item.y(), 35.0));
    assert!(approx(left_item.height(), 165.0));
    assert!(approx(rt_item.y(), 35.0 + (80.0 - 20.0) * 0.5));
    assert!(approx(rt_item.height(), 20.0));
    assert!(approx(rb_item.y(), 120.0 + (80.0 - 20.0) * 0.5));
    assert!(approx(rb_item.height(), 20.0));
}

#[test]
fn grid_layout_explicit_positions_skip_occupied_and_hidden() {
    let mut arena = ItemArena::new();
    let grid = arena.create(None, "GridLayout");
    arena.set_size(grid, 200.0, 100.0);
    let a = with_implicit(&mut arena, Some(grid), 20.0, 20.0);
    arena.item_mut(a).unwrap().layout.row = Some(0);
    arena.item_mut(a).unwrap().layout.column = Some(1);
    let auto = with_implicit(&mut arena, Some(grid), 20.0, 20.0);
    let hidden = with_implicit(&mut arena, Some(grid), 20.0, 20.0);
    arena.set_visible(hidden, false);
    arena.item_mut(hidden).unwrap().layout.row = Some(0);
    arena.item_mut(hidden).unwrap().layout.column = Some(0);
    let auto2 = with_implicit(&mut arena, Some(grid), 20.0, 20.0);
    let _ = resolve_layouts(&mut arena);
    // Auto children fill the first free cells in the hidden child's column too.
    assert!(approx(arena.get(a).unwrap().x(), arena.get(auto).unwrap().x() + arena.get(auto).unwrap().width()));
    assert!(arena.get(auto).unwrap().x() == 0.0 || arena.get(auto).unwrap().x() < arena.get(a).unwrap().x());
    assert!(arena.get(auto2).unwrap().x().is_finite());
}

#[test]
fn resolve_tree_combines_anchored_layout_and_children() {
    let mut arena = ItemArena::new();
    let root = arena.create(None, "Item");
    arena.set_size(root, 400.0, 300.0);
    let row = arena.create(Some(root), "RowLayout");
    {
        let att = &mut arena.item_mut(row).unwrap().anchors;
        att.set_left(kani_quick::AnchorTarget::Parent);
        att.set_right(kani_quick::AnchorTarget::Parent);
        att.set_top(kani_quick::AnchorTarget::Parent);
        att.margins = kani_quick::Margins::new(10.0, 20.0, 10.0, 0.0);
    }
    let a = with_implicit(&mut arena, Some(row), 50.0, 30.0);
    let b = with_implicit(&mut arena, Some(row), 50.0, 30.0);
    arena.item_mut(b).unwrap().layout.fill_width = true;
    let report = resolve_tree(&mut arena);
    assert!(report.anchor_diagnostics.is_empty());
    let row_item = arena.get(row).unwrap();
    assert!(approx(row_item.x(), 10.0));
    assert!(approx(row_item.width(), 380.0));
    assert!(approx(row_item.height(), 30.0)); // implicit height
    assert!(approx(row_item.y(), 20.0));
    assert!(approx(arena.get(a).unwrap().x(), 0.0));
    assert!(approx(arena.get(b).unwrap().width(), 330.0));
    assert!(approx(arena.get(b).unwrap().x(), 50.0));
}
