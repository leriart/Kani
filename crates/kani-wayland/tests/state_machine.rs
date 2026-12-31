use kani_wayland::{
    Action, Anchors, CompositorEvent, EventLoop, FocusTarget, InputRegion, KeyState, Layer,
    Margins, OutputId, OutputInfo, PopupPhase, PopupSpec, ScaleState, StateConfig, StateError,
    SurfacePhase, SurfacePool, WindowSpec,
};

fn panel_spec() -> WindowSpec {
    WindowSpec::for_namespace("panel")
        .with_anchors(Anchors::TOP | Anchors::LEFT | Anchors::RIGHT)
        .with_size(1920, 32)
        .with_exclusive_zone(32)
}

fn configure(loop_: &mut EventLoop, surface: kani_wayland::SurfaceId, serial: u32, w: u32, h: u32) -> Vec<Action> {
    loop_.push_event(CompositorEvent::LayerConfigure {
        surface,
        serial,
        width: w,
        height: h,
    });
    loop_.process_pending()
}

#[test]
fn create_surface_emits_initial_commit_and_waits_for_configure() {
    let mut loop_ = EventLoop::new();
    let id = loop_.create_surface(panel_spec()).unwrap();
    let actions = loop_.take_actions();

    assert_eq!(actions.len(), 3);
    match &actions[0] {
        Action::CreateSurface {
            surface,
            generation,
            config,
            kind,
            recycled,
        } => {
            assert_eq!(*surface, id);
            assert_eq!(*generation, 1);
            assert_eq!(config.width, 1920);
            assert_eq!(config.height, 32);
            assert_eq!(config.exclusive_zone, 32);
            assert_eq!(*kind, kani_wayland::SurfaceKind::Layer);
            assert!(!recycled);
        }
        other => panic!("unexpected action: {other:?}"),
    }
    assert!(matches!(actions[1], Action::SetInputRegion { .. }));
    assert_eq!(actions[2], Action::CommitSurface { surface: id });

    let state = loop_.state().surface(id).unwrap();
    assert_eq!(state.phase, SurfacePhase::PendingInitialConfigure);
    assert!(!state.mapped);
    assert_eq!(state.spec.layer, Layer::Top);
    assert_eq!(state.input_region, InputRegion::Full);
}

#[test]
fn configure_acks_and_allocates_scale_aware_buffer() {
    let mut loop_ = EventLoop::new();
    let id = loop_.create_surface(panel_spec()).unwrap();
    let _ = loop_.take_actions();

    let actions = configure(&mut loop_, id, 7, 1920, 0);
    // Configure width wins, zero height falls back to requested 32.
    assert!(actions.contains(&Action::AckConfigure {
        surface: id,
        serial: 7
    }));
    assert!(actions.contains(&Action::UpdateScale {
        surface: id,
        scale: loop_.state().surface(id).unwrap().scale,
    }));
    assert!(actions.contains(&Action::AttachBuffer {
        surface: id,
        size: (1920, 32),
    }));
    assert!(actions.contains(&Action::CommitSurface { surface: id }));
    assert!(actions.contains(&Action::RequestFrame { surface: id }));

    let state = loop_.state().surface(id).unwrap();
    assert_eq!(state.phase, SurfacePhase::Mapped);
    assert!(state.mapped);
    assert!(state.pending_frame);
    assert_eq!(state.logical_size, (1920, 32));
    assert_eq!(state.last_serial, Some(7));
    assert_eq!(state.scale_snapshot().buffer_size, (1920, 32));
}

#[test]
fn repeated_configures_ack_latest_serial() {
    let mut loop_ = EventLoop::new();
    let id = loop_.create_surface(panel_spec()).unwrap();
    let _ = loop_.take_actions();
    let _ = configure(&mut loop_, id, 1, 1920, 32);
    let actions = configure(&mut loop_, id, 2, 2560, 40);
    assert!(actions.contains(&Action::AckConfigure {
        surface: id,
        serial: 2
    }));
    assert!(actions.contains(&Action::AttachBuffer {
        surface: id,
        size: (2560, 40),
    }));
    // No duplicate frame callback while one is already pending.
    assert!(!actions.contains(&Action::RequestFrame { surface: id }));
    assert_eq!(
        loop_.state().surface(id).unwrap().last_serial,
        Some(2)
    );
}

#[test]
fn frame_done_emits_frame_ready() {
    let mut loop_ = EventLoop::new();
    let id = loop_.create_surface(panel_spec().with_scale(2.0)).unwrap();
    let _ = loop_.take_actions();
    let _ = configure(&mut loop_, id, 1, 1920, 32);
    loop_.push_event(CompositorEvent::FrameDone { surface: id });
    let actions = loop_.process_pending();
    assert_eq!(
        actions,
        vec![Action::FrameReady {
            surface: id,
            logical_size: (1920, 32),
            buffer_size: (3840, 64),
            scale: 2.0,
            fractional: false,
        }]
    );
    let state = loop_.state().surface(id).unwrap();
    assert!(!state.pending_frame);
    assert_eq!(state.frames_presented, 1);

    // A stray frame callback without a pending request is ignored.
    loop_.push_event(CompositorEvent::FrameDone { surface: id });
    assert!(loop_.process_pending().is_empty());
}

#[test]
fn closed_event_destroys_and_optionally_recreates() {
    let mut loop_ = EventLoop::with_config(StateConfig {
        recreate_on_close: false,
        ..StateConfig::default()
    });
    let id = loop_.create_surface(panel_spec()).unwrap();
    let _ = loop_.take_actions();
    let _ = configure(&mut loop_, id, 1, 1920, 32);
    loop_.push_event(CompositorEvent::LayerClosed { surface: id });
    let actions = loop_.process_pending();
    assert_eq!(
        actions,
        vec![Action::DestroySurface {
            surface: id,
            generation: 1
        }]
    );
    assert_eq!(loop_.state().surface(id).unwrap().phase, SurfacePhase::Closed);
    assert_eq!(loop_.state().pool().free_count(), 1);

    // Reloading a closed surface creates a fresh generation/slot.
    loop_.reload_surface(id, panel_spec().with_size(1280, 28)).unwrap();
    let actions = loop_.take_actions();
    match &actions[0] {
        Action::CreateSurface {
            surface,
            generation,
            config,
            recycled,
            ..
        } => {
            assert_eq!(*surface, id);
            assert_eq!(*generation, 2);
            assert_eq!(config.height, 28);
            assert!(*recycled);
        }
        other => panic!("unexpected action: {other:?}"),
    }
}

#[test]
fn recreate_on_close_recycles_pool_slot() {
    let mut loop_ = EventLoop::new();
    let id = loop_.create_surface(panel_spec()).unwrap();
    let _ = loop_.take_actions();
    let _ = configure(&mut loop_, id, 1, 1920, 32);
    loop_.push_event(CompositorEvent::LayerClosed { surface: id });
    let actions = loop_.process_pending();
    assert_eq!(
        actions[0],
        Action::DestroySurface {
            surface: id,
            generation: 1
        }
    );
    match &actions[1] {
        Action::CreateSurface {
            surface,
            generation,
            recycled,
            ..
        } => {
            assert_eq!(*surface, id);
            assert_eq!(*generation, 2);
            assert!(recycled);
        }
        other => panic!("unexpected action: {other:?}"),
    }
    let state = loop_.state().surface(id).unwrap();
    assert_eq!(state.phase, SurfacePhase::PendingInitialConfigure);
    assert_eq!(state.generation, 2);
    assert_eq!(state.reloads, 0);
    assert_eq!(loop_.state().pool().in_use_count(), 1);
}

#[test]
fn reload_updates_spec_margins_layer_and_waits_for_configure() {
    let mut loop_ = EventLoop::new();
    let id = loop_.create_surface(panel_spec()).unwrap();
    let _ = loop_.take_actions();
    let _ = configure(&mut loop_, id, 1, 1920, 32);

    let updated = WindowSpec::for_namespace("panel")
        .with_layer(Layer::Overlay)
        .with_anchors(Anchors::TOP | Anchors::LEFT | Anchors::RIGHT)
        .with_size(1920, 40)
        .with_margins(Margins::new(4, 8, 0, 8))
        .with_exclusive_zone(40);
    loop_.reload_surface(id, updated.clone()).unwrap();
    let actions = loop_.take_actions();
    assert!(matches!(&actions[0], Action::ApplySpec { surface, config }
        if *surface == id && config.layer == Layer::Overlay && config.height == 40 && config.margins.top == 4));
    assert!(actions.contains(&Action::CommitSurface { surface: id }));

    let state = loop_.state().surface(id).unwrap();
    assert_eq!(state.phase, SurfacePhase::Reloading);
    assert_eq!(state.reloads, 1);
    assert!(state.mapped);

    // Next configure returns to Mapped with the new margins applied.
    let _ = configure(&mut loop_, id, 2, 0, 0);
    let state = loop_.state().surface(id).unwrap();
    assert_eq!(state.phase, SurfacePhase::Mapped);
    assert_eq!(state.logical_size, (1920, 40));
    assert_eq!(state.resolved.margins, Margins::new(4, 8, 0, 8));
}

#[test]
fn reload_can_change_role_between_layer_and_utility() {
    let mut loop_ = EventLoop::new();
    let id = loop_.create_surface(panel_spec()).unwrap();
    let _ = loop_.take_actions();
    let _ = configure(&mut loop_, id, 1, 1920, 32);
    let utility = WindowSpec::for_namespace("utility")
        .with_size(320, 200)
        .with_keyboard_interactivity(kani_wayland::KeyboardInteractivity::OnDemand);
    loop_.reload_surface(id, utility).unwrap();
    let actions = loop_.take_actions();
    assert!(matches!(actions[0], Action::DestroySurface { surface, .. } if surface == id));
    match &actions[1] {
        Action::CreateSurface {
            surface,
            kind,
            recycled,
            ..
        } => {
            // Role change uses a different pool key, so a fresh slot is used.
            assert_ne!(*surface, id);
            assert_eq!(*kind, kani_wayland::SurfaceKind::Utility);
            assert!(!*recycled);
        }
        other => panic!("unexpected action: {other:?}"),
    }
}

#[test]
fn utility_window_uses_xdg_configure_sequence() {
    let mut loop_ = EventLoop::new();
    let spec = WindowSpec::for_namespace("utility")
        .with_size(320, 200)
        .with_keyboard_interactivity(kani_wayland::KeyboardInteractivity::OnDemand);
    let id = loop_.create_surface(spec).unwrap();
    let _ = loop_.take_actions();

    loop_.push_event(CompositorEvent::XdgToplevelConfigure {
        surface: id,
        width: 640,
        height: 0,
    });
    let _ = loop_.process_pending();
    // Not acked until xdg_surface.configure delivers a serial.
    assert!(loop_.state().surface(id).unwrap().last_serial.is_none());

    loop_.push_event(CompositorEvent::XdgSurfaceConfigure { surface: id, serial: 42 });
    let actions = loop_.process_pending();
    assert!(actions.contains(&Action::AckXdgConfigure { surface: id, serial: 42 }));
    assert!(actions.contains(&Action::AttachBuffer {
        surface: id,
        size: (640, 200),
    }));
    assert_eq!(loop_.state().surface(id).unwrap().logical_size, (640, 200));

    // close event behaves like compositor close
    loop_.push_event(CompositorEvent::XdgToplevelClose { surface: id });
    let actions = loop_.process_pending();
    assert!(matches!(actions[0], Action::DestroySurface { surface, .. } if surface == id));
}

#[test]
fn fractional_scale_updates_buffer_and_viewport() {
    let mut loop_ = EventLoop::new();
    let id = loop_.create_surface(panel_spec().with_scale(1.0)).unwrap();
    let _ = loop_.take_actions();
    let _ = configure(&mut loop_, id, 1, 100, 30);
    // Drain configured actions and complete frame.
    let _ = loop_.take_actions();

    loop_.push_event(CompositorEvent::FractionalScalePreferred {
        surface: id,
        numerator: 180,
    });
    let actions = loop_.process_pending();
    let state = loop_.state().surface(id).unwrap();
    let snap = state.scale_snapshot();
    assert!(snap.fractional);
    assert_eq!(snap.effective_scale, 1.5);
    assert_eq!(snap.buffer_scale, 2);
    assert_eq!(snap.buffer_size, (150, 45));
    assert_eq!(snap.viewport_destination, Some((100, 30)));
    assert!(actions.contains(&Action::UpdateScale {
        surface: id,
        scale: state.scale,
    }));
    assert!(actions.contains(&Action::AttachBuffer {
        surface: id,
        size: (150, 45),
    }));
}

#[test]
fn multi_output_binding_scale_and_hotplug_relocation() {
    let mut loop_ = EventLoop::new();
    let dp1 = OutputId(1);
    let hdmi = OutputId(2);
    loop_.push_events([
        CompositorEvent::OutputAdded { output: dp1 },
        CompositorEvent::OutputName {
            output: dp1,
            name: "DP-1".into(),
        },
        CompositorEvent::OutputScale {
            output: dp1,
            factor: 2,
        },
        CompositorEvent::OutputMode {
            output: dp1,
            width: 3840,
            height: 2160,
        },
        CompositorEvent::OutputDone { output: dp1 },
        CompositorEvent::OutputAdded { output: hdmi },
        CompositorEvent::OutputName {
            output: hdmi,
            name: "HDMI-A-1".into(),
        },
        CompositorEvent::OutputDone { output: hdmi },
    ]);
    let _ = loop_.process_pending();

    let out = loop_.state().output(dp1).unwrap();
    assert_eq!(out.name.as_deref(), Some("DP-1"));
    assert_eq!(out.scale, 2);
    assert_eq!(out.mode, Some((3840, 2160)));
    assert!(out.done);
    assert_eq!(loop_.state().output_by_name("HDMI-A-1"), Some(hdmi));
    assert_eq!(loop_.state().outputs().count(), 2);

    let spec = panel_spec().with_output("DP-1").with_scale(1.0);
    let id = loop_.create_surface(spec).unwrap();
    let _ = loop_.take_actions();
    let state = loop_.state().surface(id).unwrap();
    assert_eq!(state.bound_output, Some(dp1));
    assert_eq!(state.scale.effective_scale(), 2.0);

    let actions = configure(&mut loop_, id, 1, 1920, 32);
    assert!(actions.contains(&Action::AttachBuffer {
        surface: id,
        size: (3840, 64),
    }));

    // Output scale change propagates to surfaces bound to it.
    let _ = loop_.take_actions();
    loop_.push_event(CompositorEvent::OutputScale {
        output: dp1,
        factor: 3,
    });
    let actions = loop_.process_pending();
    assert!(actions.iter().any(|a| matches!(a, Action::UpdateScale { surface, scale }
        if *surface == id && scale.effective_scale() == 3.0)));
    assert_eq!(loop_.state().surface(id).unwrap().scale_snapshot().buffer_size, (5760, 96));

    // Removing the output relocates (recreates) the surface without output.
    loop_.push_event(CompositorEvent::OutputRemoved { output: dp1 });
    let actions = loop_.process_pending();
    assert!(matches!(actions[0], Action::DestroySurface { surface, generation } if surface == id && generation == 1));
    match &actions[1] {
        Action::CreateSurface { surface, generation, config, .. } => {
            assert_eq!(*surface, id);
            assert_eq!(*generation, 2);
            assert_eq!(config.output, None);
        }
        other => panic!("unexpected action: {other:?}"),
    }
    assert!(loop_.state().output(dp1).is_none());
    assert_eq!(loop_.state().surface(id).unwrap().bound_output, None);
    assert_eq!(loop_.state().surface(id).unwrap().spec.output, None);
}

#[test]
fn output_name_arriving_late_binds_pending_surface() {
    let mut loop_ = EventLoop::new();
    let out = OutputId(1);
    let id = loop_
        .create_surface(panel_spec().with_output("DP-1"))
        .unwrap();
    let _ = loop_.take_actions();
    assert_eq!(loop_.state().surface(id).unwrap().bound_output, None);

    loop_.push_events([
        CompositorEvent::OutputAdded { output: out },
        CompositorEvent::OutputScale {
            output: out,
            factor: 2,
        },
        CompositorEvent::OutputName {
            output: out,
            name: "DP-1".into(),
        },
    ]);
    let _ = loop_.process_pending();
    let state = loop_.state().surface(id).unwrap();
    assert_eq!(state.bound_output, Some(out));
    assert_eq!(state.scale.effective_scale(), 2.0);
}

#[test]
fn keyboard_focus_and_key_events_tracked() {
    let mut loop_ = EventLoop::new();
    let id = loop_
        .create_surface(panel_spec().with_keyboard_interactivity(
            kani_wayland::KeyboardInteractivity::OnDemand,
        ))
        .unwrap();
    let _ = loop_.take_actions();
    loop_.push_event(CompositorEvent::KeyboardEnter {
        target: FocusTarget::Surface(id),
    });
    let _ = loop_.process_pending();
    assert_eq!(loop_.state().keyboard_focus(), Some(FocusTarget::Surface(id)));
    assert!(loop_.state().surface(id).unwrap().focused);

    loop_.push_event(CompositorEvent::Key {
        key: 30,
        state: KeyState::Pressed,
        time: 1234,
        serial: 9,
    });
    let _ = loop_.process_pending();
    let key = loop_.state().last_key().unwrap();
    assert_eq!(key.key, 30);
    assert_eq!(key.state, KeyState::Pressed);

    loop_.push_event(CompositorEvent::KeyboardLeave {
        target: FocusTarget::Surface(id),
    });
    let _ = loop_.process_pending();
    assert!(loop_.state().keyboard_focus().is_none());
    assert!(!loop_.state().surface(id).unwrap().focused);
}

#[test]
fn popup_lifecycle_grab_focus_and_escape_dismiss() {
    let mut loop_ = EventLoop::new();
    let parent = loop_.create_surface(panel_spec()).unwrap();
    let _ = loop_.take_actions();
    let _ = configure(&mut loop_, parent, 1, 1920, 32);

    let mut spec = PopupSpec::new(parent, 240, 180);
    spec.position = (10, 32);
    spec.grab = true;
    let popup = loop_.create_popup(spec).unwrap();
    let actions = loop_.take_actions();
    assert!(matches!(&actions[0], Action::CreatePopup { popup: p, parent: par, .. }
        if *p == popup && *par == parent));

    loop_.push_event(CompositorEvent::PopupConfigure {
        popup,
        serial: 5,
        x: 10,
        y: 32,
        width: 240,
        height: 180,
    });
    let actions = loop_.process_pending();
    assert!(actions.contains(&Action::AckPopupConfigure { popup, serial: 5 }));
    assert!(actions.contains(&Action::CommitPopup { popup }));
    assert!(actions.contains(&Action::GrabPopup { popup }));
    let state = loop_.state().popup(popup).unwrap();
    assert_eq!(state.phase, PopupPhase::Mapped);
    assert_eq!(state.geometry, Some((10, 32, 240, 180)));
    assert!(state.grabbed);

    // Pointer focus enters popup, then keyboard focus and Escape dismiss it.
    loop_.push_event(CompositorEvent::PointerEnter {
        target: FocusTarget::Popup(popup),
        x: 15.0,
        y: 40.0,
    });
    loop_.push_event(CompositorEvent::KeyboardEnter {
        target: FocusTarget::Popup(popup),
    });
    let _ = loop_.process_pending();
    assert!(loop_.state().popup(popup).unwrap().focused);
    assert_eq!(loop_.state().focused_popup(), Some(popup));
    assert_eq!(loop_.state().pointer_position(), (15.0, 40.0));

    loop_.push_event(CompositorEvent::Key {
        key: 1,
        state: KeyState::Pressed,
        time: 5,
        serial: 6,
    });
    let actions = loop_.process_pending();
    assert!(actions.contains(&Action::DestroyPopup { popup }));
    assert_eq!(loop_.state().popup(popup).unwrap().phase, PopupPhase::Closed);
    assert!(loop_.state().keyboard_focus().is_none());
}

#[test]
fn closing_parent_destroys_popups() {
    let mut loop_ = EventLoop::with_config(StateConfig {
        recreate_on_close: false,
        ..StateConfig::default()
    });
    let parent = loop_.create_surface(panel_spec()).unwrap();
    let _ = loop_.take_actions();
    let popup = loop_.create_popup(PopupSpec::new(parent, 100, 100)).unwrap();
    let _ = loop_.take_actions();
    loop_.push_event(CompositorEvent::PopupDone { popup });
    let actions = loop_.process_pending();
    assert_eq!(actions, vec![Action::DestroyPopup { popup }]);
    assert_eq!(loop_.state().popup(popup).unwrap().phase, PopupPhase::Closed);

    // New popup, then parent closes -> popup destroyed first.
    let popup2 = loop_.create_popup(PopupSpec::new(parent, 100, 100)).unwrap();
    let _ = loop_.take_actions();
    loop_.push_event(CompositorEvent::LayerClosed { surface: parent });
    let actions = loop_.process_pending();
    assert!(actions.contains(&Action::DestroyPopup { popup: popup2 }));
    assert!(actions.iter().any(|a| matches!(a, Action::DestroySurface { surface, .. } if *surface == parent)));
}

#[test]
fn popup_requires_active_parent() {
    let mut loop_ = EventLoop::with_config(StateConfig {
        recreate_on_close: false,
        ..StateConfig::default()
    });
    let parent = loop_.create_surface(panel_spec()).unwrap();
    let _ = loop_.take_actions();
    loop_.close_surface(parent).unwrap();
    let _ = loop_.take_actions();
    let err = loop_.create_popup(PopupSpec::new(parent, 100, 100)).unwrap_err();
    assert_eq!(err, StateError::PopupParentNotActive(parent));
    let err = loop_.create_popup(PopupSpec::new(kani_wayland::SurfaceId(99), 100, 100)).unwrap_err();
    assert_eq!(err, StateError::UnknownSurface(kani_wayland::SurfaceId(99)));
}

#[test]
fn windowspec_popup_namespace_requires_create_popup() {
    let mut loop_ = EventLoop::new();
    let err = loop_.create_surface(WindowSpec::for_namespace("popup")).unwrap_err();
    assert_eq!(err, StateError::PopupRequiresParent);
}

#[test]
fn wallpaper_is_click_through_and_panel_input_region_can_be_masked() {
    let mut loop_ = EventLoop::new();
    let wallpaper = loop_
        .create_surface(
            WindowSpec::for_namespace("wallpaper")
                .with_size(1920, 1080)
                .with_exclusive_zone(-1),
        )
        .unwrap();
    let actions = loop_.take_actions();
    assert!(actions.iter().any(|a| matches!(a, Action::SetInputRegion { surface, region: InputRegion::Empty } if *surface == wallpaper)));
    assert_eq!(loop_.state().surface(wallpaper).unwrap().input_region, InputRegion::Empty);

    let panel = loop_.create_surface(panel_spec()).unwrap();
    let _ = loop_.take_actions();
    let mask = InputRegion::rounded_rect(1920, 32, 8);
    loop_.set_input_region(panel, mask.clone()).unwrap();
    let actions = loop_.take_actions();
    assert!(actions.contains(&Action::SetInputRegion {
        surface: panel,
        region: mask.clone(),
    }));
    assert_eq!(loop_.state().surface(panel).unwrap().input_region, mask);
}

#[test]
fn namespace_layer_defaults_flow_into_creation() {
    let mut loop_ = EventLoop::new();
    let dock = loop_
        .create_surface(WindowSpec::for_namespace("dock").with_size(1920, 48))
        .unwrap();
    let wall = loop_
        .create_surface(WindowSpec::for_namespace("wallpaper"))
        .unwrap();
    let actions = loop_.take_actions();
    let mut seen = Vec::new();
    for action in actions {
        if let Action::CreateSurface { surface, config, .. } = action {
            seen.push((surface, config.layer, config.exclusive_zone, config.anchors));
        }
    }
    assert!(seen.contains(&(
        dock,
        Layer::Top,
        0,
        Anchors::BOTTOM | Anchors::LEFT | Anchors::RIGHT
    )));
    assert!(seen.contains(&(wall, Layer::Background, -1, Anchors::ALL)));
    // Wallpaper spec anchors ALL + size None resolves to 0x0; configure fills
    // in the real output dimensions.
    loop_.push_event(CompositorEvent::LayerConfigure {
        surface: wall,
        serial: 1,
        width: 1920,
        height: 1080,
    });
    let _ = loop_.process_pending();
    assert_eq!(loop_.state().surface(wall).unwrap().logical_size, (1920, 1080));
}

#[test]
fn globals_and_unknown_errors() {
    let mut loop_ = EventLoop::new();
    loop_.push_events([
        CompositorEvent::GlobalAdded {
            name: 1,
            interface: "wl_compositor".into(),
            version: 6,
        },
        CompositorEvent::GlobalAdded {
            name: 2,
            interface: "zwlr_layer_shell_v1".into(),
            version: 4,
        },
    ]);
    let _ = loop_.process_pending();
    assert_eq!(loop_.state().globals().count(), 2);
    loop_.push_event(CompositorEvent::GlobalRemoved { name: 1 });
    let _ = loop_.process_pending();
    assert_eq!(loop_.state().globals().count(), 1);

    assert_eq!(
        loop_.reload_surface(kani_wayland::SurfaceId(99), panel_spec()),
        Err(StateError::UnknownSurface(kani_wayland::SurfaceId(99)))
    );

    let id = loop_.create_surface(panel_spec()).unwrap();
    let _ = loop_.take_actions();
    loop_.close_surface(id).unwrap();
    let _ = loop_.take_actions();
    assert_eq!(
        loop_.reload_surface(id, panel_spec()),
        Err(StateError::SurfaceDestroyed(id))
    );
}

#[test]
fn event_queue_steps_one_event_at_a_time() {
    let mut loop_ = EventLoop::new();
    let id = loop_.create_surface(panel_spec()).unwrap();
    let _ = loop_.take_actions();
    loop_.push_events([
        CompositorEvent::LayerConfigure {
            surface: id,
            serial: 1,
            width: 1920,
            height: 32,
        },
        CompositorEvent::FrameDone { surface: id },
    ]);
    assert_eq!(loop_.pending_events(), 2);
    let first = loop_.step().unwrap();
    assert!(first.iter().any(|a| matches!(a, Action::AckConfigure { serial: 1, .. })));
    assert_eq!(loop_.pending_events(), 1);
    let second = loop_.step().unwrap();
    assert!(matches!(second[0], Action::FrameReady { .. }));
    assert_eq!(loop_.processed_events(), 2);
    assert!(loop_.step().is_none());
}

#[test]
fn pool_matches_state_recycling_across_namespaces() {
    let mut pool = SurfacePool::new(4);
    let spec = panel_spec();
    let slot = pool.acquire(spec.pool_key());
    assert_eq!(slot.id.raw(), 1);
    assert!(pool.release(slot.id));
    let reused = pool.acquire(spec.pool_key());
    assert!(reused.reused);
    assert_eq!(reused.id, slot.id);
    assert_eq!(reused.generation, 2);
    assert_eq!(ScaleState::new(1.0).buffer_scale(), 1);
}

#[test]
fn reload_to_different_output_recreates_surface() {
    let mut loop_ = EventLoop::new();
    let dp1 = OutputId(1);
    let hdmi = OutputId(2);
    loop_.push_events([
        CompositorEvent::OutputAdded { output: dp1 },
        CompositorEvent::OutputName {
            output: dp1,
            name: "DP-1".into(),
        },
        CompositorEvent::OutputAdded { output: hdmi },
        CompositorEvent::OutputName {
            output: hdmi,
            name: "HDMI-A-1".into(),
        },
    ]);
    let _ = loop_.process_pending();
    let id = loop_
        .create_surface(panel_spec().with_output("DP-1"))
        .unwrap();
    let _ = loop_.take_actions();
    let _ = configure(&mut loop_, id, 1, 1920, 32);
    let _ = loop_.take_actions();

    loop_
        .reload_surface(id, panel_spec().with_output("HDMI-A-1"))
        .unwrap();
    let actions = loop_.take_actions();
    assert!(matches!(actions[0], Action::DestroySurface { surface, generation } if surface == id && generation == 1));
    match &actions[1] {
        Action::CreateSurface {
            surface,
            generation,
            config,
            recycled,
            ..
        } => {
            assert_eq!(*surface, id);
            assert_eq!(*generation, 2);
            assert_eq!(config.output.as_deref(), Some("HDMI-A-1"));
            assert!(*recycled);
        }
        other => panic!("unexpected action: {other:?}"),
    }
    assert_eq!(loop_.state().surface(id).unwrap().bound_output, Some(hdmi));
}

#[test]
fn reload_panel_to_dock_rekeys_pool_slot() {
    let mut loop_ = EventLoop::new();
    let id = loop_.create_surface(panel_spec()).unwrap();
    let _ = loop_.take_actions();
    let _ = configure(&mut loop_, id, 1, 1920, 32);
    let _ = loop_.take_actions();

    let dock = WindowSpec::for_namespace("dock").with_size(1920, 48);
    loop_.reload_surface(id, dock.clone()).unwrap();
    let actions = loop_.take_actions();
    // Same role family: applied in place, no recreate.
    assert!(matches!(&actions[0], Action::ApplySpec { surface, config }
        if *surface == id && config.layer == Layer::Top));
    assert!(!actions
        .iter()
        .any(|a| matches!(a, Action::DestroySurface { .. })));

    loop_.close_surface(id).unwrap();
    let _ = loop_.take_actions();
    let reopened = loop_.create_surface(dock).unwrap();
    let actions = loop_.take_actions();
    assert_eq!(reopened, id);
    match &actions[0] {
        Action::CreateSurface {
            surface,
            generation,
            recycled,
            ..
        } => {
            assert_eq!(*surface, id);
            assert_eq!(*generation, 2);
            assert!(*recycled);
        }
        other => panic!("unexpected action: {other:?}"),
    }
}

#[test]
fn output_struct_is_accessible_from_state() {
    let mut loop_ = EventLoop::new();
    let output = loop_.state().new_output_id();
    loop_.push_event(CompositorEvent::OutputAdded { output });
    let _ = loop_.process_pending();
    let info: &OutputInfo = loop_.state().output(output).unwrap();
    assert_eq!(info.scale, 1);
    assert_eq!(info.mode, None);
}


#[test]
fn explicit_request_frame_and_discard_surface() {
    let mut loop_ = EventLoop::new();
    let id = loop_.create_surface(panel_spec()).unwrap();
    let _ = loop_.take_actions();
    // Requesting before configure is allowed and emits RequestFrame once.
    assert!(loop_.request_frame(id).unwrap());
    assert_eq!(loop_.take_actions(), vec![Action::RequestFrame { surface: id }]);
    assert!(!loop_.request_frame(id).unwrap());
    assert!(loop_.take_actions().is_empty());

    let _ = configure(&mut loop_, id, 1, 1920, 32);
    // Frame callback already pending from configure? configure clears via
    // FrameDone only; complete it first then request again.
    loop_.push_event(CompositorEvent::FrameDone { surface: id });
    let _ = loop_.process_pending();
    assert!(loop_.request_frame(id).unwrap());
    assert_eq!(loop_.take_actions(), vec![Action::RequestFrame { surface: id }]);

    loop_.close_surface(id).unwrap();
    let _ = loop_.take_actions();
    assert_eq!(
        loop_.request_frame(id),
        Err(StateError::SurfaceDestroyed(id))
    );
    assert_eq!(
        loop_.request_frame(kani_wayland::SurfaceId(99)),
        Err(StateError::UnknownSurface(kani_wayland::SurfaceId(99)))
    );

    // Discard removes the closed slot from the pool/state entirely.
    assert!(loop_.state().pool().slot(id).is_some());
    assert!(loop_.discard_surface(id));
    assert!(loop_.state().surface(id).is_none());
    assert!(loop_.state().pool().slot(id).is_none());
    assert!(!loop_.discard_surface(id));
}

#[test]
fn corner_and_notch_namespaces_use_kwin_defaults() {
    let mut loop_ = EventLoop::new();
    let corner = loop_
        .create_surface(
            WindowSpec::for_namespace("corner").with_size(1920, 12),
        )
        .unwrap();
    let notch = loop_
        .create_surface(
            WindowSpec::for_namespace("notch")
                .with_anchors(Anchors::TOP | Anchors::LEFT | Anchors::RIGHT)
                .with_size(1920, 40),
        )
        .unwrap();
    let actions = loop_.take_actions();
    assert!(actions.iter().any(|a| matches!(a, Action::SetInputRegion { surface, region: InputRegion::Empty } if *surface == corner)));
    assert!(actions.iter().any(|a| matches!(a, Action::SetInputRegion { surface, region: InputRegion::Full } if *surface == notch)));
    let corner_state = loop_.state().surface(corner).unwrap();
    assert_eq!(corner_state.spec.layer, Layer::Overlay);
    assert_eq!(corner_state.input_region, InputRegion::Empty);
    assert_eq!(corner_state.resolved.exclusive_zone, 0);
    let notch_state = loop_.state().surface(notch).unwrap();
    assert_eq!(notch_state.spec.layer, Layer::Overlay);
    assert_eq!(notch_state.input_region, InputRegion::Full);
}
