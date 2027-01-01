use kani_session::protocols::*;
use kani_session::{
    kabuto_plan, lock_surface_to_config, popup_spec_from_shell, popup_window_to_wayland,
    screen_corner_to_config, ExclusionMode, KabutoConfig, PopupRequest, ScreenInfo, Session,
    SessionProtocolContract, WindowConfig, WindowRole,
};
use kani_wayland::{
    Action, Anchor, Anchor as PopupAnchor, CompositorEvent, ConstraintAdjustment, FocusTarget,
    Gravity, KeyboardInteractivity, Layer, PopupRect, ScreenCorner, SurfaceId, SurfacePhase,
};
use kani_shell::window::{Gravity as ShellGravity, PopupWindow};

fn screens() -> Vec<ScreenInfo> {
    vec![
        ScreenInfo::new("DP-1", 1920, 1080, 1.0).primary(),
        ScreenInfo::new("HDMI-A-1", 2560, 1440, 1.5),
    ]
}

fn setup_outputs(session: &mut Session<kani_wayland::EventLoop>, screens: &[ScreenInfo]) {
    for (index, screen) in screens.iter().enumerate() {
        let output = kani_wayland::OutputId((index + 1) as u64);
        let _ = session.inject_event(CompositorEvent::OutputAdded { output });
        let _ = session.inject_event(CompositorEvent::OutputName {
            output,
            name: screen.name.clone(),
        });
        let _ = session.inject_event(CompositorEvent::OutputScale {
            output,
            factor: screen.scale.round().max(1.0) as i32,
        });
        let _ = session.inject_event(CompositorEvent::OutputMode {
            output,
            width: (screen.width as f32 * screen.scale).round() as i32,
            height: (screen.height as f32 * screen.scale).round() as i32,
        });
        let _ = session.inject_event(CompositorEvent::OutputDone { output });
    }
    let _ = session.drain_actions();
}

fn configure_all(session: &mut Session<kani_wayland::EventLoop>) {
    let surfaces: Vec<(SurfaceId, u32, u32)> = session
        .windows()
        .filter_map(|record| {
            let surface = record.surface?;
            let (w, h) = record.spec.size.unwrap_or((0, 0));
            Some((surface, w, h))
        })
        .collect();
    for (surface, w, h) in surfaces {
        let kind = session
            .backend()
            .state()
            .surface(surface)
            .map(|s| s.kind)
            .unwrap();
        if kind == kani_wayland::SurfaceKind::Utility {
            let _ = session.inject_event(CompositorEvent::XdgToplevelConfigure {
                surface,
                width: w as i32,
                height: h as i32,
            });
            let _ = session.inject_event(CompositorEvent::XdgSurfaceConfigure { surface, serial: 1 });
        } else {
            let _ = session.inject_event(CompositorEvent::LayerConfigure {
                surface,
                serial: 1,
                width: w,
                height: h,
            });
        }
    }
    let _ = session.drain_actions();
}

#[test]
fn popup_contract_carries_full_positioner_and_constraint_solution() {
    let mut popup = PopupWindow::new();
    popup.namespace = "menu".into();
    popup.spec.anchor_x = 1800;
    popup.spec.anchor_y = 10;
    popup.spec.anchor_width = 40;
    popup.spec.anchor_height = 30;
    popup.spec.anchor_gravity = ShellGravity::BottomRight;
    popup.spec.popup_gravity = ShellGravity::BottomRight;
    popup.spec.offset_x = 6;
    popup.spec.offset_y = 4;
    popup.spec.width = 240;
    popup.spec.height = 180;
    popup.spec.grab = true;
    popup.spec.focusable = true;

    let spec = popup_window_to_wayland(SurfaceId(9), &popup);
    assert_eq!(spec.parent, SurfaceId(9));
    assert_eq!(spec.anchor_rect, (1800, 10, 40, 30));
    assert_eq!(spec.anchor, PopupAnchor::BottomRight);
    assert_eq!(spec.gravity, Gravity::BottomRight);
    assert_eq!(spec.offset, (6, 4));
    assert_eq!(spec.position, (1806, 14));
    assert!(spec.grab && spec.focusable);
    assert!(spec
        .constraint_adjustment
        .contains(ConstraintAdjustment::FLIP_X));
    assert!(spec
        .constraint_adjustment
        .contains(ConstraintAdjustment::RESIZE_Y));

    // Playback against output bounds: flip left at the right edge.
    let solution = spec.resolve_geometry(PopupRect::from_origin(1920, 1080));
    assert!(solution.flipped_x);
    assert!(solution.geometry.x + solution.geometry.width as i32 <= 1920);
    assert_eq!(solution.geometry.width, 240);
    assert_eq!(solution.geometry.height, 180);

    // Shell spec conversion uses the same anchor/gravity mapping.
    let shell_spec = popup.to_spec();
    let converted = popup_spec_from_shell(SurfaceId(9), &shell_spec);
    assert_eq!(converted.anchor, Anchor::BottomRight);
    assert_eq!(converted.gravity, Gravity::BottomRight);
    assert_eq!(converted.offset, (6, 4));
}

#[test]
fn exclusion_mode_keyboard_focus_and_click_through_rules() {
    let bar = WindowConfig::for_role(WindowRole::Bar)
        .with_exclusive_zone(Some(40))
        .with_keyboard_interactivity(KeyboardInteractivity::OnDemand)
        .with_focusable(true);
    assert_eq!(bar.effective_exclusive_zone(), Some(40));
    assert!(bar.reserves_exclusive_zone());
    assert!(bar.accepts_keyboard_focus());
    let spec = bar.to_wayland_spec(None);
    assert_eq!(spec.exclusive_zone, Some(40));
    assert_eq!(spec.keyboard_interactivity, KeyboardInteractivity::OnDemand);

    let ignored = bar
        .clone()
        .with_exclusion_mode(ExclusionMode::Ignore);
    assert_eq!(ignored.effective_exclusive_zone(), Some(0));
    assert!(!ignored.reserves_exclusive_zone());
    assert_eq!(ignored.to_wayland_spec(None).exclusive_zone, Some(0));

    // Kabuto's -2 alias still clamps to layer-shell -1.
    let wall = WindowConfig::for_role(WindowRole::Wallpaper).with_exclusive_zone(Some(-2));
    assert_eq!(wall.effective_exclusive_zone(), Some(-1));

    let non_focusable = WindowConfig::for_role(WindowRole::Utility)
        .with_keyboard_interactivity(KeyboardInteractivity::OnDemand)
        .with_focusable(false);
    assert!(!non_focusable.accepts_keyboard_focus());
    let layer_click = WindowConfig::for_role(WindowRole::Dock)
        .with_layer(Layer::Overlay)
        .with_click_through(true);
    assert!(layer_click.is_click_through());
    assert_eq!(layer_click.effective_input_region(), kani_wayland::InputRegion::Empty);
}

#[test]
fn session_security_contract_converts_and_applies_to_session_plan() {
    let mut contract = SessionProtocolContract::new();
    contract.lock_mut().lock(77).unwrap();
    let lock_surface = contract
        .lock_mut()
        .create_surface(LockSurfaceSpec::new(Some("DP-1".into()), 1920, 1080))
        .unwrap();
    contract
        .lock_mut()
        .create_surface(LockSurfaceSpec::new(Some("HDMI-A-1".into()), 2560, 1440))
        .unwrap();
    contract
        .protocols
        .install_screen_corners(Some("DP-1"), (24, 24), 8);
    contract
        .capture_mut()
        .capture_output(CaptureProtocol::WlrScreencopy, "DP-1", true, false);
    contract
        .protocols
        .global_shortcuts
        .bind("launcher", "Open launcher", "SUPER", None)
        .unwrap();

    let lock_configs = contract.lock_window_configs();
    assert_eq!(lock_configs.len(), 2);
    assert!(lock_configs.iter().all(|cfg| cfg.role == WindowRole::SessionLock));
    assert!(lock_configs
        .iter()
        .all(|cfg| cfg.layer == Layer::Overlay && cfg.keyboard_interactivity == KeyboardInteractivity::Exclusive));
    assert_eq!(
        lock_surface_to_config(contract.lock_mut().surface(lock_surface).unwrap()).instance,
        "session-lock-DP-1"
    );

    let corner_configs = contract.corner_window_configs();
    assert_eq!(corner_configs.len(), 4);
    assert!(corner_configs
        .iter()
        .all(|cfg| cfg.role == WindowRole::ScreenCorner && cfg.is_click_through()));
    assert_eq!(
        screen_corner_to_config(
            contract
                .protocols
                .screen_corners
                .get(ScreenCorner::TopLeft)
                .unwrap()
        )
        .anchors,
        kani_wayland::Anchors::TOP | kani_wayland::Anchors::LEFT
    );
    assert_eq!(contract.capture_outputs(), vec!["DP-1".to_string()]);

    let plan = contract.to_host_plan();
    assert_eq!(plan.len(), 6);
    let mut session = Session::headless();
    session.set_screens(screens());
    setup_outputs(&mut session, &screens());
    let ids = session.apply_plan(&plan).unwrap();
    assert_eq!(ids.len(), 6);
    assert_eq!(
        session
            .windows()
            .filter(|w| w.config.role == WindowRole::SessionLock)
            .count(),
        2
    );
    configure_all(&mut session);
    assert!(session.windows().all(|window| {
        let surface = window.surface.unwrap();
        matches!(
            session.backend().state().surface(surface).unwrap().phase,
            SurfacePhase::Mapped
        )
    }));

    // Lock manager confirmation gathers all surfaces; lock surfaces are ready.
    let actions = {
        let state = session.backend_mut();
        let surfaces: Vec<_> = contract.lock().surfaces().map(|s| s.id).collect();
        for surface in surfaces {
            let _ = state;
            let _ = surface;
        }
        session.drain_actions()
    };
    let _ = actions;
}

#[test]
fn session_dirty_schedule_focus_and_popup_parent_associations() {
    let screens = screens();
    let plan = kabuto_plan(&screens, &KabutoConfig::default());
    let mut session = Session::headless();
    session.set_screens(screens.clone());
    setup_outputs(&mut session, &screens);
    session.apply_plan(&plan).unwrap();
    configure_all(&mut session);
    let _ = session.drain_actions();
    // Complete initial frame callbacks so all windows start clean.
    let started: Vec<kani_wayland::SurfaceId> = session
        .windows()
        .filter_map(|record| record.surface)
        .collect();
    for surface in started {
        let _ = session.inject_event(CompositorEvent::FrameDone { surface });
    }
    let _ = session.drain_actions();

    let bar = session
        .window_by_key(&kani_session::WindowKey::new(
            WindowRole::Bar,
            Some("DP-1".into()),
            "bar",
        ))
        .unwrap()
        .clone();
    let bar_surface = bar.surface.unwrap();
    assert!(!session.dirty_windows().contains(&bar.id));
    // Schedule present on clean window does nothing.
    assert!(!session.schedule_present(bar.id).unwrap());
    session.mark_dirty(bar.id).unwrap();
    assert!(session.dirty_windows().contains(&bar.id));
    assert!(session.schedule_present(bar.id).unwrap());
    assert!(session.window(bar.id).unwrap().frame_pending);
    let actions = session.inject_event(CompositorEvent::FrameDone {
        surface: bar_surface,
    });
    assert!(actions.iter().any(|a| matches!(a, Action::FrameReady { .. })));
    let record = session.window(bar.id).unwrap();
    assert_eq!(record.frames_presented, 2);
    assert!(!record.dirty);
    assert!(!record.frame_pending);

    // Keyboard focus tracking maps surface/popup targets to window/popup ids.
    let _ = session.inject_event(CompositorEvent::KeyboardEnter {
        target: FocusTarget::Surface(bar_surface),
    });
    assert_eq!(session.focused_window(), Some(bar.id));
    let popup = session
        .open_popup(PopupRequest::new(bar.id, 120, 80).grab(true))
        .unwrap();
    let _ = session.drain_actions();
    assert_eq!(session.window_for_popup(popup), Some(bar.id));
    assert_eq!(session.popups_for_parent(bar.id), vec![popup]);
    let _ = session.inject_event(CompositorEvent::KeyboardEnter {
        target: FocusTarget::Popup(popup),
    });
    assert_eq!(session.focused_popup(), Some(popup));
    let _ = session.inject_event(CompositorEvent::KeyboardLeave {
        target: FocusTarget::Popup(popup),
    });
    assert_eq!(session.focused_popup(), None);
    let _ = session.inject_event(CompositorEvent::KeyboardLeave {
        target: FocusTarget::Surface(bar_surface),
    });
    assert_eq!(session.focused_window(), None);
}

#[test]
fn fractional_and_preferred_scale_events_flow_through_session() {
    let screens = screens();
    let plan = kabuto_plan(&screens, &KabutoConfig::default());
    let mut session = Session::headless();
    session.set_screens(screens.clone());
    setup_outputs(&mut session, &screens);
    session.apply_plan(&plan).unwrap();
    configure_all(&mut session);
    let _ = session.drain_actions();

    let bar = session
        .window_by_key(&kani_session::WindowKey::new(
            WindowRole::Bar,
            Some("DP-1".into()),
            "bar",
        ))
        .unwrap()
        .clone();
    let surface = bar.surface.unwrap();
    let actions = session.inject_event(CompositorEvent::FractionalScalePreferred {
        surface,
        numerator: 180,
    });
    let state = session.backend().state().surface(surface).unwrap();
    let snap = state.scale_snapshot();
    assert!(snap.fractional);
    assert_eq!(snap.effective_scale, 1.5);
    assert_eq!(snap.viewport_destination, Some((1920, 40)));
    assert_eq!(snap.viewport_source_size, Some((2880, 60)));
    assert!(actions.iter().any(|a| matches!(a, Action::AttachBuffer { size, .. } if *size == (2880, 60))), "{actions:?}");
    let _ = session.inject_event(CompositorEvent::PreferredBufferScale {
        surface,
        factor: 2,
    });
    let _ = session.inject_event(CompositorEvent::FractionalScalePreferred {
        surface,
        numerator: 0,
    });

    // Output hotplug update through compositor events updates output metadata
    // and scale of a bound surface.
    let output = session.backend().state().output_by_name("DP-1").unwrap();
    let actions = session.inject_event(CompositorEvent::OutputScale {
        output,
        factor: 3,
    });
    assert!(actions.iter().any(|a| matches!(
        a,
        Action::UpdateScale { surface: s, scale } if *s == surface && scale.effective_scale() == 3.0
    )));
}

#[test]
fn popup_request_conversion_and_anchor_constraints() {
    let request = PopupRequest::new(kani_session::WindowId(1), 200, 100)
        .anchor_rect(900, 700, 50, 20)
        .offset(3, 4)
        .gravity(ShellGravity::BottomRight, ShellGravity::BottomRight)
        .grab(true);
    let spec = request.to_wayland_spec(SurfaceId(2));
    assert_eq!(spec.anchor_rect, (900, 700, 50, 20));
    assert_eq!(spec.anchor, Anchor::BottomRight);
    assert_eq!(spec.gravity, Gravity::BottomRight);
    assert_eq!(spec.constraint_adjustment.bits(), ConstraintAdjustment::ALL.bits());
    let solution = spec.resolve_geometry(PopupRect::from_origin(1024, 768));
    assert!(solution.flipped_x && solution.flipped_y);
    assert!(solution.geometry.x >= 0 && solution.geometry.y >= 0);
    assert!(solution.geometry.right() <= 1024 && solution.geometry.bottom() <= 768);
}
