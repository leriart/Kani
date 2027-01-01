use kani_wayland::{
    Action, Anchor, Anchors, CompositorEvent, ConstraintAdjustment, EventLoop, FocusTarget,
    Gravity, InputRegion, KeyboardInteractivity, KeyState, Positioner, PopupPhase, PopupRect,
    PopupSpec, StateConfig, WindowSpec,
};

fn panel_spec() -> WindowSpec {
    WindowSpec::for_namespace("panel")
        .with_anchors(Anchors::TOP | Anchors::LEFT | Anchors::RIGHT)
        .with_size(1920, 32)
        .with_exclusive_zone(32)
}

fn configure(loop_: &mut EventLoop, surface: kani_wayland::SurfaceId, serial: u32, w: u32, h: u32) {
    loop_.push_event(CompositorEvent::LayerConfigure {
        surface,
        serial,
        width: w,
        height: h,
    });
    let _ = loop_.process_pending();
}

#[test]
fn popup_positioner_reposition_tokens_and_grab_focus() {
    let mut loop_ = EventLoop::new();
    let parent = loop_.create_surface(panel_spec()).unwrap();
    let _ = loop_.take_actions();
    configure(&mut loop_, parent, 1, 1920, 32);
    let _ = loop_.take_actions();

    let spec = PopupSpec::new(parent, 240, 180)
        .with_anchor_rect(100, 0, 24, 24)
        .with_anchor(Anchor::BottomLeft)
        .with_gravity(Gravity::BottomRight)
        .with_offset(4, 2)
        .with_constraint_adjustment(ConstraintAdjustment::ALL)
        .with_grab(true)
        .with_focusable(true)
        .with_reactive(true);
    let popup = loop_.create_popup(spec.clone()).unwrap();
    let actions = loop_.take_actions();
    match actions
        .iter()
        .find(|a| matches!(a, Action::CreatePopup { .. }))
        .unwrap()
    {
        Action::CreatePopup { spec, .. } => {
            assert_eq!(spec.anchor, Anchor::BottomLeft);
            assert_eq!(spec.gravity, Gravity::BottomRight);
            assert_eq!(spec.anchor_rect, (100, 0, 24, 24));
            assert!(spec.reactive && spec.focusable && spec.grab);
        }
        _ => unreachable!(),
    }

    loop_.push_event(CompositorEvent::PopupConfigure {
        popup,
        serial: 7,
        x: 104,
        y: 26,
        width: 240,
        height: 180,
    });
    let actions = loop_.process_pending();
    assert!(actions.contains(&Action::AckPopupConfigure { popup, serial: 7 }));
    assert!(actions.contains(&Action::CommitPopup { popup }));
    assert!(actions.contains(&Action::GrabPopup { popup }));
    let state = loop_.state().popup(popup).unwrap();
    assert_eq!(state.phase, PopupPhase::Mapped);
    assert!(state.grabbed);
    assert!(state.focused);
    assert_eq!(
        loop_.state().keyboard_focus(),
        Some(FocusTarget::Popup(popup))
    );

    // Reposition with a fresh token and verify the compositor ack.
    let positioner = Positioner::new(240, 180)
        .with_anchor_rect(200, 0, 24, 24)
        .with_anchor(Anchor::BottomRight)
        .with_gravity(Gravity::BottomLeft)
        .with_constraint_adjustment(ConstraintAdjustment::ALL);
    let token = loop_.state_mut().reposition_popup(popup, positioner.clone()).unwrap();
    assert_eq!(token, 1);
    let actions = loop_.take_actions();
    assert!(actions.contains(&Action::RepositionPopup {
        popup,
        token: 1,
        positioner: positioner.clone(),
    }));

    // Stale/wrong token is ignored.
    loop_.push_event(CompositorEvent::PopupRepositioned { popup, token: 99 });
    assert!(loop_.process_pending().is_empty());

    loop_.push_event(CompositorEvent::PopupRepositioned { popup, token });
    let actions = loop_.process_pending();
    assert_eq!(actions, vec![Action::PopupRepositioned { popup, token }]);
    let state = loop_.state().popup(popup).unwrap();
    assert_eq!(state.last_reposition_token, Some(token));
    assert_eq!(state.reposition_count, 1);
    assert!(state.pending_reposition.is_none());
    assert_eq!(state.positioner, positioner);

    // Escape dismisses the focused popup and clears focus.
    loop_.push_event(CompositorEvent::Key {
        key: 1,
        state: KeyState::Pressed,
        time: 4,
        serial: 9,
    });
    let actions = loop_.process_pending();
    assert!(actions.contains(&Action::DestroyPopup { popup }));
    assert!(loop_.state().keyboard_focus().is_none());

    // Repositioning a closed popup is rejected.
    let err = loop_
        .state_mut()
        .reposition_popup(popup, positioner)
        .unwrap_err();
    assert_eq!(err, kani_wayland::StateError::PopupNotMapped(popup));
}

#[test]
fn popup_focusable_false_and_geometry_solver() {
    let mut loop_ = EventLoop::new();
    let parent = loop_.create_surface(panel_spec()).unwrap();
    let _ = loop_.take_actions();
    configure(&mut loop_, parent, 1, 1920, 32);
    let spec = PopupSpec::new(parent, 120, 80)
        .with_anchor_rect(1900, 0, 16, 16)
        .with_anchor(Anchor::BottomRight)
        .with_gravity(Gravity::BottomRight)
        .with_constraint_adjustment(ConstraintAdjustment::ALL)
        .with_grab(true)
        .with_focusable(false);
    let solution = spec.resolve_geometry(PopupRect::from_origin(1920, 1080));
    assert!(solution.flipped_x);
    assert!(solution.geometry.x <= 1920 - 120);
    assert_eq!(solution.geometry.width, 120);

    let popup = loop_.create_popup(spec).unwrap();
    let _ = loop_.take_actions();
    loop_.push_event(CompositorEvent::PopupConfigure {
        popup,
        serial: 1,
        x: 1800,
        y: 16,
        width: 120,
        height: 80,
    });
    let actions = loop_.process_pending();
    assert!(actions.contains(&Action::GrabPopup { popup }));
    // Non-focusable popups grab pointer input but do not take keyboard focus.
    assert!(!loop_.state().popup(popup).unwrap().focused);
    assert!(loop_.state().keyboard_focus().is_none());
}

#[test]
fn output_hotplug_update_and_logical_physical_math() {
    let mut loop_ = EventLoop::new();
    let out = kani_wayland::OutputId(1);
    loop_.push_events([
        CompositorEvent::OutputAdded { output: out },
        CompositorEvent::OutputName {
            output: out,
            name: "DP-1".into(),
        },
        CompositorEvent::OutputPosition { output: out, x: 1920, y: 0 },
        CompositorEvent::OutputPhysicalSize {
            output: out,
            width: 600,
            height: 340,
        },
        CompositorEvent::OutputMode {
            output: out,
            width: 3840,
            height: 2160,
        },
        CompositorEvent::OutputScale { output: out, factor: 2 },
        CompositorEvent::OutputRefresh {
            output: out,
            refresh_mhz: 60_000,
        },
        CompositorEvent::OutputDone { output: out },
    ]);
    let _ = loop_.process_pending();
    let info = loop_.state().output(out).unwrap();
    assert_eq!(info.position, (1920, 0));
    assert_eq!(info.physical_size, Some((600, 340)));
    assert_eq!(info.refresh_mhz, Some(60_000));
    assert_eq!(info.physical_size(), Some((3840, 2160)));
    assert_eq!(info.logical_size(), Some((1920, 1080)));
    assert_eq!(info.effective_scale(), 2.0);
    assert!(!info.swaps_axes());

    // Rotation swaps axes and fractional scale affects logical size.
    loop_.push_events([
        CompositorEvent::OutputGeometry {
            output: out,
            make: "Dell".into(),
            model: "U2720Q".into(),
            transform: 1,
        },
        CompositorEvent::OutputFractionalScale {
            output: out,
            numerator: 180,
        },
    ]);
    let _ = loop_.process_pending();
    let info = loop_.state().output(out).unwrap();
    assert!(info.swaps_axes());
    assert!((info.effective_scale() - 1.5).abs() < 1e-6);
    // Rotated mode swaps axes before scale: 2160/1.5 x 3840/1.5.
    assert_eq!(info.logical_size(), Some((1440, 2560)));

    // Update output mode and scale in place (hotplug update) and verify
    // dependent surfaces get new scale/buffer actions.
    let id = loop_
        .create_surface(panel_spec().with_output("DP-1").with_scale(1.0))
        .unwrap();
    let _ = loop_.take_actions();
    configure(&mut loop_, id, 1, 100, 30);
    loop_.push_event(CompositorEvent::FrameDone { surface: id });
    let _ = loop_.process_pending();
    let _ = loop_.take_actions();
    loop_.push_events([
        CompositorEvent::OutputMode {
            output: out,
            width: 2560,
            height: 1440,
        },
        CompositorEvent::OutputScale { output: out, factor: 3 },
        CompositorEvent::OutputDone { output: out },
    ]);
    let actions = loop_.process_pending();
    assert!(actions.iter().any(|a| matches!(
        a,
        Action::UpdateScale { surface, scale } if *surface == id && scale.effective_scale() == 3.0
    )));
    assert!(actions.iter().any(|a| matches!(
        a,
        Action::AttachBuffer { surface, size } if *surface == id && *size == (300, 90)
    )));
    assert!(actions.contains(&Action::RequestFrame { surface: id }));
    assert_eq!(loop_.state().output(out).unwrap().mode, Some((2560, 1440)));

    // Removing the output unbinds and recreates the surface.
    loop_.push_event(CompositorEvent::OutputRemoved { output: out });
    let actions = loop_.process_pending();
    assert!(matches!(actions[0], Action::DestroySurface { surface, .. } if surface == id));
    assert!(loop_.state().output(out).is_none());
    assert_eq!(loop_.state().outputs().count(), 0);
}

#[test]
fn fractional_scale_viewport_source_destination_and_preferred_buffer_scale() {
    let mut loop_ = EventLoop::new();
    let id = loop_.create_surface(panel_spec().with_scale(1.0)).unwrap();
    let _ = loop_.take_actions();
    configure(&mut loop_, id, 1, 101, 33);
    let _ = loop_.take_actions();

    loop_.push_event(CompositorEvent::FractionalScalePreferred {
        surface: id,
        numerator: 180,
    });
    let actions = loop_.process_pending();
    assert!(actions.iter().any(|a| matches!(a, Action::UpdateScale { .. })));
    let state = loop_.state().surface(id).unwrap();
    let snap = state.scale_snapshot();
    assert!(snap.fractional);
    assert_eq!(snap.logical_size, (101, 33));
    assert_eq!(snap.effective_scale, 1.5);
    assert_eq!(snap.buffer_scale, 2);
    assert_eq!(snap.buffer_size, (152, 50));
    assert_eq!(snap.viewport_source_size, Some((152, 50)));
    assert_eq!(snap.viewport_destination, Some((101, 33)));
    assert_eq!(state.scale.logical_to_physical(101.0), 151.5);
    assert_eq!(state.scale.physical_to_logical(151.5), 101.0);
    assert_eq!(state.scale.logical_size_to_buffer((101, 33)), (152, 50));
    assert!(state.dirty);

    // Clear fractional scale then apply the surface preferred buffer scale.
    loop_.push_event(CompositorEvent::FractionalScalePreferred {
        surface: id,
        numerator: 0,
    });
    let _ = loop_.process_pending();
    loop_.push_event(CompositorEvent::PreferredBufferScale {
        surface: id,
        factor: 2,
    });
    let actions = loop_.process_pending();
    assert!(actions.iter().any(|a| matches!(a, Action::UpdateScale { surface, scale }
        if *surface == id && scale.effective_scale() == 2.0)));
    assert!(actions.iter().any(|a| matches!(a, Action::AttachBuffer { surface, size }
        if *surface == id && *size == (202, 66))));
    let state = loop_.state().surface(id).unwrap();
    assert_eq!(state.scale.preferred_buffer_scale, Some(2));
    assert_eq!(state.scale_snapshot().buffer_size, (202, 66));
    assert_eq!(state.scale_snapshot().viewport_destination, None);
}

#[test]
fn dirty_present_scheduling_and_frame_callbacks() {
    let mut loop_ = EventLoop::new();
    let id = loop_.create_surface(panel_spec()).unwrap();
    let _ = loop_.take_actions();
    // Drain initial configure frame callback.
    loop_.push_event(CompositorEvent::LayerConfigure {
        surface: id,
        serial: 1,
        width: 1920,
        height: 32,
    });
    let _ = loop_.process_pending();
    loop_.push_event(CompositorEvent::FrameDone { surface: id });
    let actions = loop_.process_pending();
    assert!(actions.iter().any(|a| matches!(a, Action::FrameReady { surface, .. } if *surface == id)));
    assert!(!loop_.state().surface(id).unwrap().dirty);

    // Mark dirty -> requests a frame once; FrameDone clears dirty.
    let actions = {
        let eq = &mut loop_;
        // Use state directly for dirty scheduling.
        assert!(eq.state_mut().mark_dirty(id).unwrap());
        eq.take_actions()
    };
    assert_eq!(actions, vec![Action::RequestFrame { surface: id }]);
    assert!(loop_.state().surface(id).unwrap().dirty);
    // A second mark while a frame is pending does not duplicate the request.
    assert!(!loop_.state_mut().mark_dirty(id).unwrap());
    loop_.push_event(CompositorEvent::FrameDone { surface: id });
    let actions = loop_.process_pending();
    assert!(matches!(actions[0], Action::FrameReady { surface, .. } if surface == id));
    assert!(!loop_.state().surface(id).unwrap().dirty);
    assert_eq!(loop_.state().surface(id).unwrap().frames_presented, 2);

    // Input region helpers used by masks.
    let region = InputRegion::rounded_rect(100, 40, 8);
    assert!(region.contains(50, 20));
    let clipped = InputRegion::from_rects([kani_wayland::Rect::new(-5, -5, 20, 20)]).clipped(100, 40);
    assert!(!clipped.contains(-1, -1));
    assert!(clipped.contains(5, 5));
    assert_eq!(clipped.bounds(), Some(kani_wayland::Rect::new(0, 0, 15, 15)));
    let moved = clipped.translated(10, 5);
    assert!(moved.contains(12, 8));
    let scaled = InputRegion::from_rects([kani_wayland::Rect::new(0, 0, 10, 10)]).scaled(1.5);
    assert_eq!(scaled.bounds(), Some(kani_wayland::Rect::new(0, 0, 15, 15)));
}

#[test]
fn layer_shell_keyboard_focus_and_exclusive_zone_semantics() {
    let mut loop_ = EventLoop::with_config(StateConfig {
        shm_fallback: false,
        ..StateConfig::default()
    });
    let panel = loop_
        .create_surface(
            panel_spec()
                .with_keyboard_interactivity(KeyboardInteractivity::OnDemand)
                .with_margins(kani_wayland::Margins::new(2, 3, 4, 5)),
        )
        .unwrap();
    let _ = loop_.take_actions();
    loop_.push_event(CompositorEvent::LayerConfigure {
        surface: panel,
        serial: 1,
        width: 1920,
        height: 32,
    });
    let _ = loop_.process_pending();
    loop_.push_event(CompositorEvent::KeyboardEnter {
        target: FocusTarget::Surface(panel),
    });
    let _ = loop_.process_pending();
    assert!(loop_.state().surface(panel).unwrap().focused);
    assert_eq!(
        loop_.state().keyboard_focus(),
        Some(FocusTarget::Surface(panel))
    );
    let margins = loop_.state().surface(panel).unwrap().resolved.margins;
    assert_eq!(margins, kani_wayland::Margins::new(2, 3, 0, 5));
}
