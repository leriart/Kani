use kani_quick::{
    Affine2D, AnchorTarget, AnimationEngine, ApproximateTextMeasurer, Color, ItemArena, ItemError,
    Margins, Point, QuickValue, Rect, TextElide, TextLayoutInput, TextMeasurer, TextStyle, TextWrap,
    Transform, TransformOrigin,
};

#[test]
fn tree_reparent_cycle_and_subtree_removal() {
    let mut arena = ItemArena::new();
    let a = arena.create(None, "Item");
    let b = arena.create(Some(a), "Item");
    let c = arena.create(Some(b), "Item");
    assert_eq!(arena.set_parent(a, Some(c)), Err(ItemError::Cycle));
    assert_eq!(arena.set_parent(a, Some(b)), Err(ItemError::Cycle));
    assert_eq!(arena.set_parent(b, Some(a)), Ok(()));
    let d = arena.create(None, "Item");
    assert_eq!(arena.add_child(a, d), Ok(()));
    assert_eq!(arena.children(a).unwrap(), &[b, d]);
    assert!(arena.remove(a));
    assert!(arena.is_empty());
    assert_eq!(arena.set_parent(b, Some(a)), Err(ItemError::NotFound));
}

#[test]
fn nested_transform_composition_and_inverse_mapping() {
    let mut arena = ItemArena::new();
    let root = arena.create(None, "Item");
    arena.set_position(root, 100.0, 50.0);
    arena.set_transform_origin(root, TransformOrigin::TopLeft);
    arena.set_rotation(root, 90.0);
    let child = arena.create(Some(root), "Item");
    arena.set_position(child, 10.0, 20.0);
    arena.set_transform_origin(child, TransformOrigin::TopLeft);
    arena.set_scale(child, 2.0);
    arena.push_transform(child, Transform::translate(5.0, 0.0));

    // child local (1,2): translate(5,0) -> rotate? local_transform applies
    // implicit rotation/scale first, then transforms list in order, then the
    // item translation. Root rotates the whole child coordinate space.
    let world = arena.world_transform(child);
    let local = Point::new(1.0, 2.0);
    let p = arena.map_to_world(child, local).unwrap();
    assert!((p.x - world.map_point(local).x).abs() < 1e-4);
    assert!((p.y - world.map_point(local).y).abs() < 1e-4);
    let back = arena.map_from_world(child, p).unwrap();
    assert!((back.x - 1.0).abs() < 1e-3);
    assert!((back.y - 2.0).abs() < 1e-3);
    // Affine2D algebra: inverse composition.
    let inv = world.inverse().unwrap();
    let identity = inv.mul(world);
    assert!(identity.is_identity_eps(1e-3));
    let mapped = world.map_rect_bounds(Rect::new(0.0, 0.0, 10.0, 10.0));
    assert!(mapped.width > 0.0 && mapped.height > 0.0);
}

#[test]
fn color_parsing_and_quick_value_interpolation() {
    assert_eq!(Color::parse("#f00").unwrap(), Color::from_rgb8(255, 0, 0));
    assert_eq!(
        Color::parse("#80102030").unwrap(),
        Color::from_rgba8(0x10, 0x20, 0x30, 0x80)
    );
    assert_eq!(Color::parse("white").unwrap(), Color::rgb(1.0, 1.0, 1.0));
    assert!(Color::parse("#12").is_err());
    assert!(Color::parse("notacolor").is_err());
    let c = Color::rgb(1.0, 0.5, 0.0).with_alpha(0.5);
    assert_eq!(c.to_hex(), "#80ff8000");
    let mid = Color::interpolate(Color::rgb(0.0, 0.0, 0.0), Color::rgb(1.0, 0.0, 0.0), 0.25);
    assert!((mid.r - 0.25).abs() < 1e-6);

    let a = QuickValue::Array(vec![QuickValue::Number(0.0), QuickValue::Bool(false)]);
    let b = QuickValue::Array(vec![QuickValue::Number(10.0), QuickValue::Bool(true)]);
    let mid = QuickValue::interpolate(&a, &b, 0.5);
    let arr = mid.as_array().unwrap();
    assert_eq!(arr[0], QuickValue::Number(5.0));
    assert_eq!(arr[1], QuickValue::Bool(false)); // booleans switch at the end
    let end = QuickValue::interpolate(&a, &b, 1.0);
    assert_eq!(end.as_array().unwrap()[1], QuickValue::Bool(true));

    let mut obj = std::collections::BTreeMap::new();
    obj.insert("x".to_string(), QuickValue::Number(2.0));
    assert_eq!(QuickValue::Object(obj).type_name(), "object");
}

#[test]
fn transforms_list_scale_rotation_and_matrix_compose() {
    let mut arena = ItemArena::new();
    let item = arena.create(None, "Item");
    arena.set_size(item, 100.0, 100.0);
    arena.set_transform_origin(item, TransformOrigin::TopLeft);
    arena.set_transforms(
        item,
        vec![
            Transform::translate(10.0, 0.0),
            Transform::rotation_at(90.0, 50.0, 50.0),
            Transform::matrix(Affine2D::scale(2.0, 2.0)),
        ],
    );
    // Just verify composition order is finite and invertible.
    let world = arena.world_transform(item);
    assert!(world.is_finite());
    let p = world.map_point(Point::new(25.0, 30.0));
    let back = world.map_point_inverse(p).unwrap();
    assert!((back.x - 25.0).abs() < 1e-3 && (back.y - 30.0).abs() < 1e-3);
}

#[test]
fn text_layout_used_to_size_text_item() {
    let mut arena = ItemArena::new();
    let text = arena.create(None, "Text");
    let measurer = ApproximateTextMeasurer::new();
    let style = TextStyle {
        wrap: TextWrap::WordWrap,
        elide: TextElide::ElideRight,
        ..TextStyle::default()
    };
    let input = TextLayoutInput::new("hello layout world", style).with_width(140.0);
    let layout = measurer.layout(&input);
    assert!(!layout.lines.is_empty());
    for line in &layout.lines {
        assert!(line.width <= 140.0 + 1e-3);
    }
    arena.set_implicit_width(text, layout.metrics.width);
    arena.set_implicit_height(text, layout.metrics.height);
    assert_eq!(arena.get(text).unwrap().width(), layout.metrics.width);
    assert!(arena.get(text).unwrap().height() > 0.0);
}

#[test]
fn behavior_and_animation_apply_through_item_arena() {
    let mut arena = ItemArena::new();
    let root = arena.create(None, "Item");
    arena.set_size(root, 400.0, 100.0);
    let child = arena.create(Some(root), "Rectangle");
    arena.set_size(child, 50.0, 20.0);
    arena.set_width(child, 100.0);
    arena.set_property(child, "color", QuickValue::String("#000000".into()));

    let mut engine = AnimationEngine::new();
    engine.add_behavior(
        child,
        "width",
        kani_quick::BehaviorConfig {
            duration_ms: 100.0,
            easing: kani_quick::Easing::InQuad,
        },
    );
    assert!(engine.set_property_with_behavior(
        &mut arena,
        child,
        "width",
        QuickValue::Number(200.0)
    ));
    // Behavior delays the change until frames tick.
    assert_eq!(arena.get(child).unwrap().width(), 100.0);
    let _ = engine.tick(&mut arena, 50.0); // InQuad(0.5)=0.25 -> 125
    assert!((arena.get(child).unwrap().width() - 125.0).abs() < 1e-3);
    let tick = engine.tick(&mut arena, 50.0);
    assert!((arena.get(child).unwrap().width() - 200.0).abs() < 1e-3);
    assert!(tick.behavior_finished.iter().any(|(i, p)| *i == child && p == "width"));
    assert!(arena.is_dirty(child));

    // Color animation through the arena's property map.
    let anim = engine.add_color(
        child,
        "color",
        Some(Color::from_rgb8(0, 0, 0)),
        Color::from_rgb8(255, 255, 255),
        100.0,
    );
    engine.start(anim);
    let _ = engine.tick(&mut arena, 50.0);
    let mid = arena.property(child, "color").unwrap().as_color().unwrap();
    assert!((mid.r - 0.5).abs() < 1e-3);
}

#[test]
fn dirty_queue_and_anchor_resolution_end_to_end() {
    let mut arena = ItemArena::new();
    let root = arena.create(None, "Rectangle");
    arena.set_size(root, 300.0, 100.0);
    let child = arena.create(Some(root), "Rectangle");
    arena.set_height(child, 20.0);
    {
        let anchors = &mut arena.item_mut(child).unwrap().anchors;
        anchors.set_left(AnchorTarget::Parent);
        anchors.set_right(AnchorTarget::Parent);
        anchors.margins = Margins::all(10.0);
    }
    let report = kani_quick::resolve_tree(&mut arena);
    assert!(!report.has_anchor_problems());
    let item = arena.get(child).unwrap();
    assert_eq!(item.x(), 10.0);
    assert_eq!(item.width(), 280.0);
    assert_eq!(arena.dirty_count(), 0);
}
