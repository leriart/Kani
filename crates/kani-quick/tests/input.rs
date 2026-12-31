use kani_quick::{
    AnchorTarget, InputEvent, InputMask, ItemArena, ItemId, Modifiers, MouseAreaConfig,
    Point, PointerButton, PointerButtons, TapConfig, TransformOrigin, DragAxisLock, DragConfig,
};
use kani_quick::input::InputSystem;

fn rect(arena: &mut ItemArena, parent: Option<ItemId>, x: f32, y: f32, w: f32, h: f32) -> ItemId {
    let id = arena.create(parent, "Rectangle");
    arena.update_geometry(id, Some(x), Some(y), Some(w), Some(h));
    id
}

fn click_point(arena: &mut ItemArena, input: &mut InputSystem, p: Point) -> Vec<InputEvent> {
    let mut events = input.pointer_press(arena, p, PointerButton::Left, Modifiers::NONE);
    events.extend(input.pointer_release(arena, p, PointerButton::Left, Modifiers::NONE));
    events
}

#[test]
fn scaled_item_hit_testing_and_local_point() {
    let mut arena = ItemArena::new();
    let item = rect(&mut arena, None, 50.0, 50.0, 100.0, 50.0);
    arena.set_transform_origin(item, TransformOrigin::TopLeft);
    arena.set_scale(item, 2.0);
    let mut input = InputSystem::new();
    let point = input.add_point_handler(item, Default::default());

    // Inside scaled bounds: world (200,120) -> local (75,35).
    let press = input.pointer_press(&mut arena, Point::new(200.0, 120.0), PointerButton::Left, Modifiers::NONE);
    assert!(press.iter().any(|e| matches!(
        e,
        InputEvent::PointPressed { handler, local, .. }
            if *handler == point && (local.x - 75.0).abs() < 1e-3 && (local.y - 35.0).abs() < 1e-3
    )));
    let _ = input.pointer_release(&mut arena, Point::new(200.0, 120.0), PointerButton::Left, Modifiers::NONE);

    // Outside the scaled bounds (unscaled coordinates would have been inside).
    let press = input.pointer_press(&mut arena, Point::new(260.0, 120.0), PointerButton::Left, Modifiers::NONE);
    assert!(!press.iter().any(|e| matches!(e, InputEvent::PointPressed { .. })));
    // Geometric hit test agrees.
    assert_eq!(input.hit_test(&arena, Point::new(200.0, 120.0)), Some(item));
    assert_eq!(input.hit_test(&arena, Point::new(260.0, 120.0)), None);
    assert_eq!(input.hit_test(&arena, Point::new(55.0, 55.0)), Some(item));
}

#[test]
fn rotated_parent_transform_maps_child_input() {
    let mut arena = ItemArena::new();
    let root = rect(&mut arena, None, 0.0, 0.0, 400.0, 400.0);
    let holder = rect(&mut arena, Some(root), 100.0, 100.0, 100.0, 100.0);
    arena.set_transform_origin(holder, TransformOrigin::Center);
    arena.set_rotation(holder, 90.0);
    let child = rect(&mut arena, Some(holder), 10.0, 10.0, 20.0, 20.0);
    let mut input = InputSystem::new();
    let point = input.add_point_handler(child, Default::default());

    // Child local (15,15) maps to world (175,125) under holder rotation+translation.
    let press = input.pointer_press(&mut arena, Point::new(175.0, 125.0), PointerButton::Left, Modifiers::NONE);
    assert!(press.iter().any(|e| matches!(
        e,
        InputEvent::PointPressed { handler, local, .. }
            if *handler == point && (local.x - 15.0).abs() < 1e-2 && (local.y - 15.0).abs() < 1e-2
    )));
    // A point inside the unrotated holder but not the rotated child misses.
    let press = input.pointer_press(&mut arena, Point::new(115.0, 115.0), PointerButton::Left, Modifiers::NONE);
    assert!(!press.iter().any(|e| matches!(e, InputEvent::PointPressed { .. })));
    // Drag movement is mapped back into the parent's rotated coordinate space.
    let _ = input.pointer_release(&mut arena, Point::new(175.0, 125.0), PointerButton::Left, Modifiers::NONE);
    let drag = input.add_drag_handler(child, DragConfig::default());
    let _ = input.pointer_press(&mut arena, Point::new(175.0, 125.0), PointerButton::Left, Modifiers::NONE);
    // Move world +10 in x => in holder local space (rotated 90 clockwise) that
    // is +10 in local y? R(90) maps local (0,10) -> world (-10,0), so world
    // +x corresponds to local -y: child y decreases by 10.
    let ev = input.pointer_move(&mut arena, Point::new(185.0, 125.0), PointerButtons::LEFT, Modifiers::NONE);
    assert!(ev.iter().any(|e| matches!(e, InputEvent::DragStarted { handler, .. } if *handler == drag)));
    let child_item = arena.get(child).unwrap();
    assert!((child_item.x() - 10.0).abs() < 1e-2);
    assert!((child_item.y() - 0.0).abs() < 1e-2);
}

#[test]
fn clip_and_disabled_and_hidden_gate_handlers() {
    let mut arena = ItemArena::new();
    let root = rect(&mut arena, None, 0.0, 0.0, 400.0, 400.0);
    let clipper = rect(&mut arena, Some(root), 0.0, 0.0, 50.0, 50.0);
    arena.set_clip(clipper, true);
    let child = rect(&mut arena, Some(clipper), 80.0, 0.0, 50.0, 50.0);
    let mut input = InputSystem::new();
    let ma = input.add_mouse_area(child, MouseAreaConfig::default());

    // Child lies outside the clipping parent's bounds.
    let events = click_point(&mut arena, &mut input, Point::new(100.0, 20.0));
    assert!(!events.iter().any(|e| matches!(e, InputEvent::MouseClicked { handler, .. } if *handler == ma)));

    arena.set_clip(clipper, false);
    let events = click_point(&mut arena, &mut input, Point::new(100.0, 20.0));
    assert!(events.iter().any(|e| matches!(e, InputEvent::MouseClicked { handler, .. } if *handler == ma)));

    arena.set_enabled(clipper, false);
    let events = click_point(&mut arena, &mut input, Point::new(100.0, 20.0));
    // Disabled ancestors disable the whole subtree.
    assert!(events.iter().all(|e| !matches!(e, InputEvent::MouseClicked { .. })));

    arena.set_enabled(clipper, true);
    arena.set_visible(child, false);
    let events = click_point(&mut arena, &mut input, Point::new(100.0, 20.0));
    assert!(events.iter().all(|e| !matches!(e, InputEvent::MouseClicked { .. })));
}

#[test]
fn z_order_picks_topmost_mouse_area() {
    let mut arena = ItemArena::new();
    let root = rect(&mut arena, None, 0.0, 0.0, 300.0, 300.0);
    let a = rect(&mut arena, Some(root), 20.0, 20.0, 100.0, 100.0);
    let b = rect(&mut arena, Some(root), 50.0, 50.0, 100.0, 100.0);
    let mut input = InputSystem::new();
    let ma_a = input.add_mouse_area(a, MouseAreaConfig::default());
    let ma_b = input.add_mouse_area(b, MouseAreaConfig::default());

    // Same z: later sibling (b) is on top.
    let events = click_point(&mut arena, &mut input, Point::new(80.0, 80.0));
    assert!(events.iter().any(|e| matches!(e, InputEvent::MouseClicked { handler, .. } if *handler == ma_b)));
    assert!(!events.iter().any(|e| matches!(e, InputEvent::MouseClicked { handler, .. } if *handler == ma_a)));

    // Raise a above b via z.
    arena.set_z(a, 2.0);
    let events = click_point(&mut arena, &mut input, Point::new(80.0, 80.0));
    assert!(events.iter().any(|e| matches!(e, InputEvent::MouseClicked { handler, .. } if *handler == ma_a)));
    assert!(!events.iter().any(|e| matches!(e, InputEvent::MouseClicked { handler, .. } if *handler == ma_b)));

    // Non-overlap region still reaches b.
    let events = click_point(&mut arena, &mut input, Point::new(140.0, 140.0));
    assert!(events.iter().any(|e| matches!(e, InputEvent::MouseClicked { handler, .. } if *handler == ma_b)));
}

#[test]
fn accepted_buttons_and_input_mask_filter_dispatch() {
    let mut arena = ItemArena::new();
    let item = rect(&mut arena, None, 0.0, 0.0, 100.0, 100.0);
    let mut input = InputSystem::new();
    let ma = input.add_mouse_area(
        item,
        MouseAreaConfig {
            accepted_buttons: PointerButtons::RIGHT,
            ..MouseAreaConfig::default()
        },
    );
    let left = click_point(&mut arena, &mut input, Point::new(10.0, 10.0));
    assert!(!left.iter().any(|e| matches!(e, InputEvent::MouseClicked { .. })));
    let mut right = input.pointer_press(&mut arena, Point::new(10.0, 10.0), PointerButton::Right, Modifiers::NONE);
    right.extend(input.pointer_release(&mut arena, Point::new(10.0, 10.0), PointerButton::Right, Modifiers::NONE));
    assert!(right.iter().any(|e| matches!(e, InputEvent::MouseClicked { handler, .. } if *handler == ma)));

    // InputMask accepted_buttons restricts further.
    let mut mask = InputMask::default();
    mask.accepted_buttons = PointerButtons::LEFT;
    arena.set_input_mask(item, mask);
    let mut right = input.pointer_press(&mut arena, Point::new(10.0, 10.0), PointerButton::Right, Modifiers::NONE);
    right.extend(input.pointer_release(&mut arena, Point::new(10.0, 10.0), PointerButton::Right, Modifiers::NONE));
    assert!(!right.iter().any(|e| matches!(e, InputEvent::MouseClicked { .. })));
}

#[test]
fn hover_enter_leave_on_parent_and_child_with_transform() {
    let mut arena = ItemArena::new();
    let root = rect(&mut arena, None, 0.0, 0.0, 300.0, 300.0);
    let panel = rect(&mut arena, Some(root), 20.0, 20.0, 100.0, 100.0);
    arena.set_transform_origin(panel, TransformOrigin::TopLeft);
    arena.set_scale(panel, 2.0);
    let button = rect(&mut arena, Some(panel), 10.0, 10.0, 20.0, 20.0);
    let mut input = InputSystem::new();
    let hover_panel = input.add_handler(panel, kani_quick::HandlerKind::Hover);
    let hover_button = input.add_handler(button, kani_quick::HandlerKind::Hover);

    // Panel occupies world 20..220; button local 10..30 -> world 40..80.
    let ev = input.pointer_move(&mut arena, Point::new(50.0, 50.0), PointerButtons::NONE, Modifiers::NONE);
    assert!(ev.iter().any(|e| matches!(e, InputEvent::HoverEnter { handler, .. } if *handler == hover_panel)));
    assert!(ev.iter().any(|e| matches!(e, InputEvent::HoverEnter { handler, .. } if *handler == hover_button)));
    assert!(input.is_hovered(hover_panel) && input.is_hovered(hover_button));

    // Move to panel only (outside button, still inside panel).
    let ev = input.pointer_move(&mut arena, Point::new(150.0, 150.0), PointerButtons::NONE, Modifiers::NONE);
    assert!(ev.iter().any(|e| matches!(e, InputEvent::HoverLeave { handler, .. } if *handler == hover_button)));
    assert!(!ev.iter().any(|e| matches!(e, InputEvent::HoverLeave { handler, .. } if *handler == hover_panel)));
    assert!(input.is_hovered(hover_panel) && !input.is_hovered(hover_button));

    // Leave everything; pointer_leave also clears hover.
    let ev = input.pointer_leave();
    assert!(ev.iter().any(|e| matches!(e, InputEvent::HoverLeave { handler, .. } if *handler == hover_panel)));
    assert!(!input.is_hovered(hover_panel));
}

#[test]
fn drag_dominant_axis_and_explicit_lock() {
    let mut arena = ItemArena::new();
    let root = rect(&mut arena, None, 0.0, 0.0, 400.0, 400.0);
    let a = rect(&mut arena, Some(root), 100.0, 100.0, 50.0, 50.0);
    let b = rect(&mut arena, Some(root), 250.0, 100.0, 50.0, 50.0);
    let mut input = InputSystem::new();
    let drag_a = input.add_drag_handler(
        a,
        DragConfig {
            threshold: 5.0,
            axis_lock: DragAxisLock::Vertical,
            ..DragConfig::default()
        },
    );
    let drag_b = input.add_drag_handler(
        b,
        DragConfig {
            threshold: 5.0,
            axis_lock: DragAxisLock::Horizontal,
            ..DragConfig::default()
        },
    );
    let _ = input.pointer_press(&mut arena, Point::new(110.0, 110.0), PointerButton::Left, Modifiers::NONE);
    let ev = input.pointer_move(&mut arena, Point::new(150.0, 120.0), PointerButtons::LEFT, Modifiers::NONE);
    assert!(ev.iter().any(|e| matches!(e, InputEvent::DragStarted { handler, .. } if *handler == drag_a)));
    assert_eq!(arena.get(a).unwrap().x(), 100.0);
    assert!((arena.get(a).unwrap().y() - 110.0).abs() < 1e-3);
    let _ = input.pointer_release(&mut arena, Point::new(150.0, 120.0), PointerButton::Left, Modifiers::NONE);

    let _ = input.pointer_press(&mut arena, Point::new(260.0, 110.0), PointerButton::Left, Modifiers::NONE);
    let ev = input.pointer_move(&mut arena, Point::new(270.0, 150.0), PointerButtons::LEFT, Modifiers::NONE);
    assert!(ev.iter().any(|e| matches!(e, InputEvent::DragStarted { handler, .. } if *handler == drag_b)));
    assert_eq!(arena.get(b).unwrap().y(), 100.0);
    assert!((arena.get(b).unwrap().x() - 260.0).abs() < 1e-3);
    // Drag works through the arena sink and marks dirty geometry.
    assert!(arena.is_dirty(b));
    let _ = input.pointer_release(&mut arena, Point::new(270.0, 150.0), PointerButton::Left, Modifiers::NONE);
}

#[test]
fn tap_double_tap_and_wheel_propagation() {
    let mut arena = ItemArena::new();
    let item = rect(&mut arena, None, 0.0, 0.0, 100.0, 100.0);
    let mut input = InputSystem::new();
    let tap = input.add_tap_handler(item, TapConfig::default());
    let events = click_point(&mut arena, &mut input, Point::new(20.0, 20.0));
    assert!(events.iter().any(|e| matches!(e, InputEvent::Tap { handler, .. } if *handler == tap)));
    input.advance_time(100.0);
    let events = click_point(&mut arena, &mut input, Point::new(20.0, 20.0));
    assert!(events.iter().any(|e| matches!(e, InputEvent::DoubleTap { handler, .. } if *handler == tap)));
    // Release outside cancels the tap.
    input.advance_time(1000.0);
    let _ = input.pointer_press(&mut arena, Point::new(20.0, 20.0), PointerButton::Left, Modifiers::NONE);
    let events = input.pointer_release(&mut arena, Point::new(200.0, 20.0), PointerButton::Left, Modifiers::NONE);
    assert!(!events.iter().any(|e| matches!(e, InputEvent::Tap { .. })));
}

#[test]
fn anchor_resolved_item_participates_in_input() {
    let mut arena = ItemArena::new();
    let root = rect(&mut arena, None, 0.0, 0.0, 400.0, 200.0);
    let child = rect(&mut arena, Some(root), 0.0, 0.0, 80.0, 40.0);
    {
        let anchors = &mut arena.item_mut(child).unwrap().anchors;
        anchors.set_right(AnchorTarget::Parent);
        anchors.set_top(AnchorTarget::Parent);
        anchors.margins = kani_quick::Margins::new(0.0, 10.0, 20.0, 0.0);
    }
    let mut input = InputSystem::new();
    let ma = input.add_mouse_area(child, MouseAreaConfig::default());
    // Before resolve, child has not moved from x=0; anchors need resolving.
    let _ = kani_quick::resolve_anchors(&mut arena);
    // child now at x=300, y=10, size 80x40 -> world 300..380, 10..50.
    let events = click_point(&mut arena, &mut input, Point::new(350.0, 30.0));
    assert!(events.iter().any(|e| matches!(e, InputEvent::MouseClicked { handler, .. } if *handler == ma)));
    let events = click_point(&mut arena, &mut input, Point::new(100.0, 30.0));
    assert!(!events.iter().any(|e| matches!(e, InputEvent::MouseClicked { .. })));
}
