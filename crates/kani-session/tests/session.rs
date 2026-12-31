use std::collections::BTreeSet;

use kani_session::{
    anchors_from_shell, anchors_to_shell, compact_full_variants, expand_variant_plan,
    floating_to_wayland, is_shell_chrome_namespace, kabuto_plan, keyboard_from_shell,
    keyboard_to_shell, layer_above_fullscreen, layer_from_shell, layer_to_shell, margins_from_shell,
    margins_to_shell, normalize_exclusive_zone, panel_to_wayland, popup_window_to_wayland,
    region_to_input_region, resolve_input_region, wayland_spec_from_shell, window_config_from_panel,
    BackendError, KabutoConfig, PopupRequest, PresentationState, ScreenInfo, ScreenRemovalPolicy,
    Session, SessionDaemon, SessionError, SessionPlan, VariantTemplate, WaylandAdapter,
    WindowBackend, WindowConfig, WindowKey, WindowRole,
};
use kani_shell::window::{
    Anchors as ShellAnchors, FloatingWindow, Gravity, KeyboardInteractivity as ShellKeyboard,
    Layer as ShellLayer, Margins as ShellMargins, PanelWindow, PopupWindow, Region,
};
use kani_wayland::{
    Action, Anchors, CompositorEvent, InputRegion, KeyboardInteractivity, Layer, Margins, OutputId,
    PopupId, Rect, SurfaceId, SurfacePhase, WindowSpec,
};

fn screen(name: &str, w: u32, h: u32, scale: f32) -> ScreenInfo {
    ScreenInfo::new(name, w, h, scale)
}

fn window_id<B: WindowBackend>(
    session: &Session<B>,
    role: WindowRole,
    screen: &str,
    instance: &str,
) -> kani_session::WindowId {
    session
        .window_by_key(&WindowKey::new(role, Some(screen.to_string()), instance))
        .expect("window key exists")
        .id
}

fn configure_all<B: WindowBackend>(session: &mut Session<B>) {
    let surfaces: Vec<(SurfaceId, u32, u32)> = session
        .windows()
        .filter_map(|record| {
            let surface = record.surface?;
            let (w, h) = record.spec.size.unwrap_or((record.spec.resolve().ok()?.width, record.spec.resolve().ok()?.height));
            if record.spec.kind() == kani_wayland::SurfaceKind::Utility {
                None
            } else {
                Some((surface, w, h))
            }
        })
        .collect();
    let mut serial = 1u32;
    for (surface, w, h) in surfaces {
        let _ = session.inject_event(CompositorEvent::LayerConfigure {
            surface,
            serial,
            width: w,
            height: h,
        });
        serial += 1;
    }
    let _ = session.drain_actions();
}

fn setup_outputs<B: WindowBackend>(session: &mut Session<B>, screens: &[ScreenInfo]) {
    let mut events = Vec::new();
    for (index, screen) in screens.iter().enumerate() {
        let output = OutputId((index + 1) as u64);
        events.push(CompositorEvent::OutputAdded { output });
        events.push(CompositorEvent::OutputName {
            output,
            name: screen.name.clone(),
        });
        events.push(CompositorEvent::OutputScale {
            output,
            factor: screen.scale.trunc().max(1.0) as i32,
        });
        events.push(CompositorEvent::OutputMode {
            output,
            width: (screen.width as f32 * screen.scale) as i32,
            height: (screen.height as f32 * screen.scale) as i32,
        });
        events.push(CompositorEvent::OutputDone { output });
    }
    for event in events {
        let _ = session.inject_event(event);
    }
    let _ = session.drain_actions();
}

#[test]
fn layer_anchor_and_keyboard_values_align_with_wayland() {
    for (shell, wayland) in [
        (ShellLayer::Background, Layer::Background),
        (ShellLayer::Bottom, Layer::Bottom),
        (ShellLayer::Top, Layer::Top),
        (ShellLayer::Overlay, Layer::Overlay),
    ] {
        assert_eq!(shell.as_u32(), wayland.as_u32());
        assert_eq!(layer_from_shell(shell), wayland);
        assert_eq!(layer_to_shell(wayland), shell);
    }
    assert_eq!(ShellLayer::from_u32(2), Some(ShellLayer::Top));
    assert_eq!(ShellLayer::from_u32(4), None);

    let anchors = ShellAnchors { top: true, bottom: false, left: true, right: false };
    let converted = anchors_from_shell(anchors);
    assert_eq!(converted, Anchors::TOP | Anchors::LEFT);
    assert_eq!(anchors.to_bits(), converted.bits());
    assert_eq!(anchors_to_shell(converted), anchors);

    let margins = ShellMargins { top: 1, bottom: 2, left: 3, right: 4 };
    assert_eq!(margins_from_shell(margins), Margins::new(1, 4, 2, 3));
    assert_eq!(margins_to_shell(margins_from_shell(margins)), margins);

    for (shell, wayland) in [
        (ShellKeyboard::None, KeyboardInteractivity::None),
        (ShellKeyboard::Exclusive, KeyboardInteractivity::Exclusive),
        (ShellKeyboard::OnDemand, KeyboardInteractivity::OnDemand),
    ] {
        assert_eq!(shell.as_u32(), wayland.as_u32());
        assert_eq!(keyboard_from_shell(shell), wayland);
        assert_eq!(keyboard_to_shell(wayland), shell);
    }
}

#[test]
fn shell_window_models_convert_to_wayland_specs_and_masks() {
    let mut panel = PanelWindow::new();
    panel.screen = Some("DP-1".into());
    panel.layer = ShellLayer::Overlay;
    panel.anchors = ShellAnchors { top: true, bottom: false, left: true, right: true };
    panel.margins = ShellMargins { top: 4, bottom: 0, left: 8, right: 8 };
    panel.implicit_width = Some(1920);
    panel.implicit_height = Some(40);
    panel.exclusive_zone = Some(-2);
    panel.keyboard_interactivity = ShellKeyboard::OnDemand;
    panel.scale = 1.5;
    panel.mask = Some(Region::from_rects([(10, 0, 200, 40), (0, 0, 0, 0)]));

    let (spec, mask) = panel_to_wayland(&panel);
    assert_eq!(spec.layer, Layer::Overlay);
    assert_eq!(spec.namespace, "panel");
    assert_eq!(spec.anchors, Anchors::TOP | Anchors::LEFT | Anchors::RIGHT);
    assert_eq!(spec.margins, Margins::new(4, 8, 0, 8));
    assert_eq!(spec.size, Some((1920, 40)));
    assert_eq!(spec.exclusive_zone, Some(-1)); // -2 clamped to layer-shell -1
    assert_eq!(normalize_exclusive_zone(-2), -1);
    assert_eq!(spec.keyboard_interactivity, KeyboardInteractivity::OnDemand);
    assert_eq!(spec.output.as_deref(), Some("DP-1"));
    assert!((spec.scale - 1.5).abs() < 1e-6);
    assert_eq!(mask, InputRegion::Rects(vec![Rect::new(10, 0, 200, 40)]));
    assert!(spec.resolve().is_ok());

    let plain = panel.to_spec();
    assert_eq!(plain.mask, panel.mask);
    assert_eq!(wayland_spec_from_shell(&plain), spec);

    let config = window_config_from_panel(&panel, Some("DP-1"));
    assert_eq!(config.role, WindowRole::Bar);
    assert_eq!(config.screen.as_deref(), Some("DP-1"));
    assert_eq!(config.mask, Some(mask));
    assert_eq!(config.exclusive_zone, Some(-1)); // normalized on conversion

    // ExclusionMode::Ignore zeroes the zone in the shell conversion.
    panel.exclusion_mode = kani_shell::window::ExclusionMode::Ignore;
    let (ignored, _) = panel_to_wayland(&panel);
    assert_eq!(ignored.exclusive_zone, Some(0));

    // Floating windows convert to xdg utility specs with position margins.
    let mut floating = FloatingWindow::new();
    floating.x = 120;
    floating.y = 80;
    floating.width = 400;
    floating.height = 240;
    floating.visible = true;
    floating.focusable = true;
    floating.scale = 1.25;
    let fspec = floating_to_wayland(&floating);
    assert_eq!(fspec.layer, Layer::Overlay);
    assert_eq!(fspec.namespace, "floating");
    assert_eq!(fspec.size, Some((400, 240)));
    assert_eq!((fspec.margins.left, fspec.margins.top), (120, 80));
    assert_eq!(fspec.keyboard_interactivity, KeyboardInteractivity::Exclusive);
    assert_eq!(fspec.kind(), kani_wayland::SurfaceKind::Utility);

    // Popups preserve size/grab and map gravity to a position offset.
    let mut popup = PopupWindow::new();
    popup.anchor_to(30, 40, 12, 12);
    popup.set_size(240, 180);
    popup.set_grab(true);
    popup.spec.offset_x = 2;
    popup.spec.offset_y = 3;
    popup.spec.popup_gravity = Gravity::BottomRight;
    let pspec = popup_window_to_wayland(SurfaceId(7), &popup);
    assert_eq!(pspec.parent, SurfaceId(7));
    assert_eq!((pspec.width, pspec.height), (240, 180));
    assert_eq!(pspec.position, (32, 43));
    assert!(pspec.grab);

    popup.spec.popup_gravity = Gravity::TopLeft;
    let pspec = popup_window_to_wayland(SurfaceId(7), &popup);
    assert_eq!(pspec.position, (32 - 240, 43 - 180));
}

#[test]
fn click_through_rules_and_masks_follow_kwin_semantics() {
    // Wallpaper, visualizer and corners are click-through by default.
    for role in [WindowRole::Wallpaper, WindowRole::Visualizer, WindowRole::ScreenCorner] {
        let cfg = WindowConfig::for_role(role);
        assert!(cfg.is_click_through(), "{role:?} should be click-through");
        assert_eq!(cfg.effective_input_region(), InputRegion::Empty);
    }
    // Panel/dock/notch are interactive even when raised to Overlay (KWin
    // keeps dock/panel scope interactive over fullscreen).
    for role in [WindowRole::Bar, WindowRole::Dock, WindowRole::Notch] {
        let cfg = WindowConfig::for_role(role).with_layer(Layer::Overlay);
        assert!(!cfg.is_click_through());
        assert_eq!(cfg.effective_input_region(), InputRegion::Full);
    }
    // Utility windows accept input unless an empty/zero mask says otherwise.
    let utility = WindowConfig::for_role(WindowRole::Utility);
    assert_eq!(utility.effective_input_region(), InputRegion::Full);
    let masked_utility = utility.clone().with_mask(InputRegion::Empty);
    assert!(masked_utility.is_click_through());
    let zero_rect = utility
        .clone()
        .with_mask(InputRegion::Rects(vec![Rect::new(0, 0, 0, 0)]));
    assert!(zero_rect.is_click_through());
    let rect_utility = utility
        .clone()
        .with_mask(InputRegion::Rects(vec![Rect::new(5, 5, 10, 10)]));
    assert_eq!(
        rect_utility.effective_input_region(),
        InputRegion::Rects(vec![Rect::new(5, 5, 10, 10)])
    );
    // Popups always accept pointer input (menu/grab chain), masks aside from
    // explicit empty masks still win.
    let popup = WindowConfig::for_role(WindowRole::Popup);
    assert_eq!(popup.effective_input_region(), InputRegion::Full);
    // `click_through` override flips the default.
    let forced = WindowConfig::for_role(WindowRole::Bar).with_click_through(true);
    assert!(forced.is_click_through());
    let wall_interactive = WindowConfig::for_role(WindowRole::Wallpaper).with_click_through(false);
    assert_eq!(wall_interactive.effective_input_region(), InputRegion::Full);
    // Region conversion drops empty rects and maps empty to Empty.
    assert_eq!(
        region_to_input_region(&Region::empty()),
        InputRegion::Empty
    );
    assert_eq!(
        region_to_input_region(&Region::from_rects([(0, 0, 0, 10)])),
        InputRegion::Empty
    );
    let region = region_to_input_region(&Region::from_rects([(1, 2, 3, 4)]));
    assert_eq!(region, InputRegion::Rects(vec![Rect::new(1, 2, 3, 4)]));

    // Layer / namespace helpers encode KWin stacking and chrome rules.
    assert!(layer_above_fullscreen(Layer::Overlay));
    assert!(!layer_above_fullscreen(Layer::Top));
    assert!(!layer_above_fullscreen(Layer::Bottom));
    assert!(!layer_above_fullscreen(Layer::Background));
    for ns in ["panel", "dock", "utility", "corner", "notch"] {
        assert!(is_shell_chrome_namespace(ns), "{ns} should be shell chrome");
    }
    assert!(!is_shell_chrome_namespace("wallpaper"));
    assert!(!is_shell_chrome_namespace("visualizer"));
    // Explicit namespace class rules still apply to generic roles.
    let ns_wallpaper = WindowConfig::for_role(WindowRole::Utility).with_namespace("wallpaper");
    assert_eq!(ns_wallpaper.effective_input_region(), InputRegion::Empty);
    assert_eq!(
        resolve_input_region(WindowRole::Dock, "dock", Layer::Overlay, None, None),
        InputRegion::Full
    );
}

#[test]
fn kabuto_minimal_profile_single_and_two_monitors_with_fractional_scale() {
    let screens = vec![
        screen("DP-1", 1920, 1080, 1.0).primary(),
        screen("HDMI-A-1", 2560, 1440, 1.5),
    ];
    let config = KabutoConfig::default();
    let plan = kabuto_plan(&screens, &config);
    // Per screen: bar, dock, wallpaper, corner-top, corner-bottom, notch;
    // visualizer is embedded in the wallpaper surface by default.
    assert_eq!(plan.len(), 12);
    assert_eq!(plan.windows_for_screen("DP-1").len(), 6);
    assert_eq!(plan.windows_for_screen("HDMI-A-1").len(), 6);

    let find = |screen_name: &str, role: WindowRole, instance: &str| -> WindowConfig {
        plan.windows
            .iter()
            .find(|cfg| {
                cfg.screen.as_deref() == Some(screen_name)
                    && cfg.role == role
                    && cfg.instance == instance
            })
            .unwrap()
            .clone()
    };

    let bar = find("DP-1", WindowRole::Bar, "bar");
    assert_eq!(bar.namespace, "panel");
    assert_eq!(bar.layer, Layer::Top);
    assert_eq!(bar.anchors, Anchors::TOP | Anchors::LEFT | Anchors::RIGHT);
    assert_eq!(bar.size, Some((1920, 40)));
    assert_eq!(bar.exclusive_zone, Some(40));
    assert_eq!(bar.keyboard_interactivity, KeyboardInteractivity::None);
    assert!(!bar.is_click_through());

    let dock = find("DP-1", WindowRole::Dock, "dock");
    assert_eq!(dock.namespace, "dock");
    assert_eq!(dock.layer, Layer::Overlay);
    assert_eq!(dock.anchors, Anchors::BOTTOM | Anchors::LEFT | Anchors::RIGHT);
    assert_eq!(dock.size, Some((1920, 52)));
    assert_eq!(dock.exclusive_zone, Some(52));

    let wallpaper = find("HDMI-A-1", WindowRole::Wallpaper, "wallpaper");
    assert_eq!(wallpaper.namespace, "wallpaper");
    assert_eq!(wallpaper.layer, Layer::Background);
    assert_eq!(wallpaper.anchors, Anchors::ALL);
    assert_eq!(wallpaper.size, Some((2560, 1440)));
    assert_eq!(wallpaper.exclusive_zone, Some(-1));
    assert!(wallpaper.is_click_through());

    let corner = find("HDMI-A-1", WindowRole::ScreenCorner, "corner-top");
    assert_eq!(corner.namespace, "corner");
    assert_eq!(corner.layer, Layer::Overlay);
    assert_eq!(corner.size, Some((2560, 12)));
    assert!(corner.is_click_through());

    let notch = find("HDMI-A-1", WindowRole::Notch, "notch");
    assert_eq!(notch.namespace, "notch");
    assert_eq!(notch.layer, Layer::Overlay);
    assert_eq!(notch.anchors, Anchors::TOP | Anchors::LEFT | Anchors::RIGHT);
    assert_eq!(notch.size, Some((2560, 40)));
    let mask = notch.effective_input_region();
    // Only the centered notch pill is interactive; the rest is click-through.
    let center = ((2560 - 52) / 2 + 26) as i32;
    assert!(mask.contains(center, 20));
    assert!(!mask.contains(10, 20));
    assert!(!mask.contains(2550, 20));

    // A separate visualizer surface can replace the embedded one.
    let separate_cfg = KabutoConfig::default().with_embedded_visualizer(false);
    let plan_sep = kabuto_plan(&screens[..1], &separate_cfg);
    assert_eq!(plan_sep.len(), 7);
    let visualizer = plan_sep
        .windows
        .iter()
        .find(|cfg| cfg.role == WindowRole::Visualizer)
        .unwrap();
    assert_eq!(visualizer.namespace, "visualizer");
    assert_eq!(visualizer.layer, Layer::Bottom);
    assert!(visualizer.is_click_through());

    let mut session = Session::headless();
    session.set_screens(screens.clone());
    setup_outputs(&mut session, &screens);
    let ids = session.apply_plan(&plan).unwrap();
    assert_eq!(ids.len(), 12);
    assert_eq!(session.windows().count(), 12);
    let create_actions = session.drain_actions();
    assert_eq!(
        create_actions
            .iter()
            .filter(|a| matches!(a, Action::CreateSurface { .. }))
            .count(),
        12
    );

    // Outputs are bound by name and the 1.5 scale propagates to specs.
    let hdmi_bar_id = window_id(&session, WindowRole::Bar, "HDMI-A-1", "bar");
    let hdmi_bar = session.window(hdmi_bar_id).unwrap();
    assert_eq!(hdmi_bar.spec.output.as_deref(), Some("HDMI-A-1"));
    assert!((hdmi_bar.spec.scale - 1.5).abs() < 1e-6);
    let hdmi_surface = hdmi_bar.surface.unwrap();
    assert_eq!(
        session
            .backend()
            .state()
            .surface(hdmi_surface)
            .unwrap()
            .bound_output,
        Some(OutputId(2))
    );
    let dp1_bar_id = window_id(&session, WindowRole::Bar, "DP-1", "bar");
    let dp1_bar = session.window(dp1_bar_id).unwrap();
    assert!((dp1_bar.spec.scale - 1.0).abs() < 1e-6);
    let dp1_surface = dp1_bar.surface.unwrap();

    configure_all(&mut session);
    let state = session.backend().state();
    let hdmi_state = state.surface(hdmi_surface).unwrap();
    assert_eq!(hdmi_state.logical_size, (2560, 40));
    assert_eq!(hdmi_state.scale_snapshot().buffer_size, (3840, 60));
    assert!(hdmi_state.mapped);
    let dp1_state = state.surface(dp1_surface).unwrap();
    assert_eq!(dp1_state.logical_size, (1920, 40));
    assert_eq!(dp1_state.scale_snapshot().buffer_size, (1920, 40));

    // Change HDMI-A-1 scale to 2.25 and verify reloads only affect that output.
    let _ = session.drain_actions();
    session.set_screen_scale("HDMI-A-1", 2.25).unwrap();
    let actions = session.drain_actions();
    assert!(actions.iter().any(|a| matches!(
        a,
        Action::ApplySpec { surface, config } if *surface == hdmi_surface && (config.scale - 2.25).abs() < 1e-6
    )));
    assert!(!actions.iter().any(|a| matches!(
        a,
        Action::ApplySpec { surface, .. } if *surface == dp1_surface
    )));
    let hdmi_bar = session.window(hdmi_bar_id).unwrap();
    assert!((hdmi_bar.spec.scale - 2.25).abs() < 1e-6);
    let dp1_bar = session.window(dp1_bar_id).unwrap();
    assert!((dp1_bar.spec.scale - 1.0).abs() < 1e-6);
}

#[test]
fn variants_expand_per_screen_by_width() {
    let screens = vec![
        screen("DP-1", 1920, 1080, 1.0).primary(),
        screen("HDMI-A-1", 1024, 768, 1.5),
    ];
    let full = WindowConfig::for_role(WindowRole::Bar)
        .with_instance("bar")
        .with_size(0, 44)
        .with_exclusive_zone(Some(44));
    let compact = WindowConfig::for_role(WindowRole::Bar)
        .with_instance("bar")
        .with_size(0, 28)
        .with_exclusive_zone(Some(28));
    let template = VariantTemplate::new(compact_full_variants(1200))
        .with_preset("full", full.clone())
        .with_preset("compact", compact.clone());

    assert_eq!(template.selected_name(1920).as_deref(), Some("full"));
    assert_eq!(template.selected_name(1024).as_deref(), Some("compact"));

    let base = WindowConfig::for_role(WindowRole::Bar);
    let plan = expand_variant_plan(&base, &template, &screens);
    assert_eq!(plan.len(), 2);
    let dp1_bar = &plan.windows[0];
    let hdmi_bar = &plan.windows[1];
    assert_eq!(dp1_bar.screen.as_deref(), Some("DP-1"));
    assert_eq!(dp1_bar.size, Some((0, 44)));
    assert_eq!(dp1_bar.exclusive_zone, Some(44));
    assert_eq!(hdmi_bar.screen.as_deref(), Some("HDMI-A-1"));
    assert_eq!(hdmi_bar.size, Some((0, 28)));
    assert_eq!(hdmi_bar.exclusive_zone, Some(28));

    let mut session = Session::headless();
    session.set_screens(screens);
    session.apply_plan(&plan).unwrap();
    let dp_id = window_id(&session, WindowRole::Bar, "DP-1", "bar");
    let hd_id = window_id(&session, WindowRole::Bar, "HDMI-A-1", "bar");
    assert_eq!(session.window(dp_id).unwrap().spec.size, Some((0, 44)));
    assert_eq!(session.window(hd_id).unwrap().spec.size, Some((0, 28)));
    assert!((session.window(hd_id).unwrap().spec.scale - 1.5).abs() < 1e-6);
    // Width 0 with opposite horizontal anchors resolves using compositor width.
    configure_all(&mut session);
    assert_eq!(
        session
            .backend()
            .state()
            .surface(session.surface_id(dp_id).unwrap())
            .unwrap()
            .logical_size,
        (0, 44)
    );
}

#[test]
fn reload_cycles_reuse_slots_without_leaking_window_records() {
    let screens = vec![screen("DP-1", 1920, 1080, 1.0).primary()];
    let mut session = Session::headless();
    session.set_screens(screens.clone());
    let plan = kabuto_plan(&screens, &KabutoConfig::default());
    session.apply_plan(&plan).unwrap();
    configure_all(&mut session);
    let surfaces_before: BTreeSet<SurfaceId> = session
        .windows()
        .filter_map(|record| record.surface)
        .collect();
    let pool_slots_before = session.backend().state().pool().slots().count();
    let records_before = session.backend().state().surfaces().count();
    assert_eq!(surfaces_before.len(), 6);
    assert_eq!(records_before, 6);
    assert_eq!(
        session.backend().state().pool().in_use_count(),
        6
    );

    // Repeated reload cycles with changed bar sizes: same logical window ids,
    // same surface ids, same pool slot count.
    let mut last_plan = plan.clone();
    for i in 0..20u32 {
        let mut updated = plan.clone();
        for cfg in &mut updated.windows {
            if cfg.role == WindowRole::Bar {
                cfg.size = Some((1920, 40 + (i % 5)));
            }
        }
        session.apply_plan(&updated).unwrap();
        let actions = session.drain_actions();
        if i > 0 {
            assert!(!actions.iter().any(|a| matches!(a, Action::CreateSurface { .. })));
            assert!(!actions.iter().any(|a| matches!(a, Action::DestroySurface { .. })));
        }
        last_plan = updated;
    }
    assert_eq!(session.windows().count(), 6);
    assert_eq!(session.backend().state().surfaces().count(), records_before);
    assert_eq!(
        session.backend().state().pool().slots().count(),
        pool_slots_before
    );
    assert_eq!(session.backend().state().pool().in_use_count(), 6);
    let surfaces_after: BTreeSet<SurfaceId> = session
        .windows()
        .filter_map(|record| record.surface)
        .collect();
    assert_eq!(surfaces_before, surfaces_after);

    // Re-applying the identical plan emits no protocol actions.
    let _ = session.drain_actions();
    session.apply_plan(&last_plan).unwrap();
    assert!(session.drain_actions().is_empty());

    // Hiding then showing a window closes/unmaps and recycles the same slot.
    let bar_id = window_id(&session, WindowRole::Bar, "DP-1", "bar");
    let bar_surface = session.surface_id(bar_id).unwrap();
    let mut hidden_plan = plan.clone();
    for cfg in &mut hidden_plan.windows {
        if cfg.role == WindowRole::Bar {
            cfg.visible = false;
        }
    }
    session.apply_plan(&hidden_plan).unwrap();
    let actions = session.drain_actions();
    assert!(actions
        .iter()
        .any(|a| matches!(a, Action::DestroySurface { surface, .. } if *surface == bar_surface)));
    assert!(session.window(bar_id).unwrap().surface.is_none());
    assert_eq!(session.backend().state().pool().free_count(), 1);

    session.apply_plan(&plan).unwrap();
    let actions = session.drain_actions();
    match actions
        .iter()
        .find(|a| matches!(a, Action::CreateSurface { .. }))
        .unwrap()
    {
        Action::CreateSurface { surface, generation, recycled, .. } => {
            assert_eq!(*surface, bar_surface);
            assert_eq!(*recycled, true);
            assert_eq!(*generation, 2);
        }
        _ => unreachable!(),
    }
    assert_eq!(session.window(bar_id).unwrap().surface, Some(bar_surface));
    assert_eq!(session.backend().state().pool().slots().count(), pool_slots_before);

    // Changing a window role changes the key: old slot is discarded, active
    // record count stays bounded to the plan size.
    let mut role_plan = plan.clone();
    for cfg in &mut role_plan.windows {
        if cfg.role == WindowRole::Notch {
            *cfg = WindowConfig::for_role(WindowRole::Utility)
                .with_screen("DP-1")
                .with_instance("notch")
                .with_size(200, 120);
        }
    }
    session.apply_plan(&role_plan).unwrap();
    let _ = session.drain_actions();
    assert_eq!(session.windows().count(), 6);
    assert_eq!(session.backend().state().surfaces().count(), 6);
    assert_eq!(
        session.backend().state().active_surfaces().count(),
        6
    );
}

#[test]
fn popups_track_parent_lifecycle_grab_and_escape() {
    let screens = vec![screen("DP-1", 1920, 1080, 1.0).primary()];
    let plan = kabuto_plan(&screens, &KabutoConfig::default());
    let mut session = Session::headless();
    session.set_screens(screens);
    session.apply_plan(&plan).unwrap();
    configure_all(&mut session);
    let bar_id = window_id(&session, WindowRole::Bar, "DP-1", "bar");
    let bar_surface = session.surface_id(bar_id).unwrap();

    // Open a menu popup from a PopupWindow model.
    let mut menu = PopupWindow::new();
    menu.anchor_to(100, 40, 24, 24);
    menu.set_size(240, 180);
    menu.set_grab(true);
    let mut popup_spec = menu.spec.clone();
    popup_spec.offset_x = 4;
    popup_spec.offset_y = 2;
    menu.spec = popup_spec;
    let popup = session.open_popup_window(bar_id, &menu).unwrap();
    let actions = session.drain_actions();
    match actions
        .iter()
        .find(|a| matches!(a, Action::CreatePopup { .. }))
        .unwrap()
    {
        Action::CreatePopup { popup: p, parent, spec } => {
            assert_eq!(*p, popup);
            assert_eq!(*parent, bar_surface);
            assert_eq!((spec.width, spec.height), (240, 180));
            assert!(spec.grab);
        }
        _ => unreachable!(),
    }
    assert_eq!(session.popup_count(), 1);
    assert_eq!(session.popup(popup).unwrap().parent, bar_id);

    // Configure -> ack/commit/grab.
    let actions = session.inject_event(CompositorEvent::PopupConfigure {
        popup,
        serial: 5,
        x: 0,
        y: 0,
        width: 240,
        height: 180,
    });
    assert!(actions.contains(&Action::AckPopupConfigure { popup, serial: 5 }));
    assert!(actions.contains(&Action::CommitPopup { popup }));
    assert!(actions.contains(&Action::GrabPopup { popup }));

    // Focus the popup and press Escape (evdev key 1): popup is dismissed.
    let _ = session.inject_event(CompositorEvent::KeyboardEnter {
        target: kani_wayland::FocusTarget::Popup(popup),
    });
    let actions = session.inject_event(CompositorEvent::Key {
        key: 1,
        state: kani_wayland::KeyState::Pressed,
        time: 1,
        serial: 6,
    });
    assert!(actions.contains(&Action::DestroyPopup { popup }));
    assert_eq!(session.popup_count(), 0);

    // Parent close via remove_window destroys open popups first.
    let menu_id = session.open_popup_window(bar_id, &menu).unwrap();
    let _ = session.drain_actions();
    let second = session
        .open_popup(PopupRequest::new(bar_id, 120, 80).grab(false))
        .unwrap();
    assert_eq!(session.popup_count(), 2);
    let _ = session.drain_actions();
    let popup_actions = session.inject_event(CompositorEvent::PopupDone { popup: second });
    assert!(popup_actions.contains(&Action::DestroyPopup { popup: second }));
    assert_eq!(session.popup_count(), 1);
    assert!(session.popup(menu_id).is_some());

    let _ = session.drain_actions();
    session.remove_window(bar_id).unwrap();
    let actions = session.drain_actions();
    assert!(actions.contains(&Action::DestroyPopup { popup: menu_id }));
    assert!(actions
        .iter()
        .any(|a| matches!(a, Action::DestroySurface { surface, .. } if *surface == bar_surface)));
    assert_eq!(session.popup_count(), 0);

    // Opening a popup on a hidden/unmapped parent fails cleanly.
    let dock_id = window_id(&session, WindowRole::Dock, "DP-1", "dock");
    let mut hidden_dock = session.window(dock_id).unwrap().config.clone();
    hidden_dock.visible = false;
    session.update_window(dock_id, hidden_dock).unwrap();
    let err = session
        .open_popup(PopupRequest::new(dock_id, 100, 100))
        .unwrap_err();
    assert_eq!(err, SessionError::WindowNotMapped(dock_id));

    // Compositor closing a parent surface with a live popup destroys both;
    // the default state config recreates the parent surface.
    let wall_id = window_id(&session, WindowRole::Wallpaper, "DP-1", "wallpaper");
    let wall_surface = session.surface_id(wall_id).unwrap();
    let popup = session
        .open_popup(PopupRequest::new(wall_id, 80, 60).grab(true))
        .unwrap();
    let _ = session.drain_actions();
    let actions = session.inject_event(CompositorEvent::LayerClosed {
        surface: wall_surface,
    });
    assert!(actions.contains(&Action::DestroyPopup { popup }));
    assert!(actions.iter().any(|a| matches!(
        a,
        Action::DestroySurface { surface, .. } if *surface == wall_surface
    )));
    assert!(actions.iter().any(|a| matches!(
        a,
        Action::CreateSurface { surface, .. } if *surface == wall_surface
    )));
    assert_eq!(session.popup_count(), 0);
}

#[test]
fn fullscreen_pause_game_mode_hide_and_hidden_unmap_rules() {
    let screens = vec![screen("DP-1", 1920, 1080, 1.0).primary()];
    let plan = kabuto_plan(&screens, &KabutoConfig::default());
    let mut session = Session::headless();
    session.set_screens(screens);
    session.apply_plan(&plan).unwrap();
    configure_all(&mut session);
    let bar_id = window_id(&session, WindowRole::Bar, "DP-1", "bar");
    let dock_id = window_id(&session, WindowRole::Dock, "DP-1", "dock");
    let wall_id = window_id(&session, WindowRole::Wallpaper, "DP-1", "wallpaper");
    let corner_id = window_id(&session, WindowRole::ScreenCorner, "DP-1", "corner-top");
    let bar_surface = session.surface_id(bar_id).unwrap();
    let wall_surface = session.surface_id(wall_id).unwrap();

    // Fullscreen on DP-1 pauses the wallpaper but keeps surfaces mapped and
    // shell chrome available unless configured to hide.
    let _ = session.drain_actions();
    session.set_fullscreen("DP-1", true).unwrap();
    assert!(session.drain_actions().is_empty());
    assert!(session.window(wall_id).unwrap().paused);
    assert!(session.window(wall_id).unwrap().visible);
    assert_eq!(session.window(wall_id).unwrap().surface, Some(wall_surface));
    assert!(!session.window(bar_id).unwrap().paused);
    assert!(session.window(bar_id).unwrap().visible);

    // Game Mode pauses the wallpaper (still mapped, paused) and unmaps shell
    // chrome (bar, dock, corners, notch).
    let _ = session.drain_actions();
    session.set_game_mode(true).unwrap();
    let actions = session.drain_actions();
    assert!(session.window(wall_id).unwrap().paused);
    assert_eq!(session.window(wall_id).unwrap().surface, Some(wall_surface));
    assert!(actions
        .iter()
        .any(|a| matches!(a, Action::DestroySurface { surface, .. } if *surface == bar_surface)));
    assert!(!session.window(bar_id).unwrap().visible);
    assert!(session.window(bar_id).unwrap().surface.is_none());
    assert!(session.window(dock_id).unwrap().surface.is_none());
    assert!(session.window(corner_id).unwrap().surface.is_none());
    assert!(session.backend().state().active_surfaces().count() < 6);

    // Leaving Game Mode remaps the chrome reusing pooled slots.
    session.set_game_mode(false).unwrap();
    let actions = session.drain_actions();
    assert!(actions.iter().any(|a| matches!(
        a,
        Action::CreateSurface { surface, recycled, .. } if *surface == bar_surface && *recycled
    )));
    assert!(session.window(bar_id).unwrap().visible);
    assert_eq!(session.window(bar_id).unwrap().surface, Some(bar_surface));
    // The output is still fullscreen, so the wallpaper remains paused.
    assert!(session.window(wall_id).unwrap().paused);

    session.set_fullscreen("DP-1", false).unwrap();
    assert!(!session.window(wall_id).unwrap().paused);

    // hide_on_fullscreen config unmaps a window on fullscreen and restores it.
    let mut notch = session
        .window_by_key(&WindowKey::new(
            WindowRole::Notch,
            Some("DP-1".to_string()),
            "notch",
        ))
        .unwrap()
        .config
        .clone();
    notch.hide_on_fullscreen = true;
    let notch_id = window_id(&session, WindowRole::Notch, "DP-1", "notch");
    session.update_window(notch_id, notch).unwrap();
    let _ = session.drain_actions();
    session.set_fullscreen("DP-1", true).unwrap();
    assert!(session.window(notch_id).unwrap().surface.is_none());
    session.set_fullscreen("DP-1", false).unwrap();
    assert!(session.window(notch_id).unwrap().surface.is_some());

    // Hidden window unmap rule: visible=false closes the surface unless
    // keep_mapped_when_hidden is set.
    let utility = WindowConfig::for_role(WindowRole::Utility)
        .with_screen("DP-1")
        .with_instance("dialog")
        .with_visible(false);
    let utility_id = session.add_window(utility.clone()).unwrap();
    assert!(session.window(utility_id).unwrap().surface.is_none());
    let utility_key = session.window(utility_id).unwrap().key.clone();
    // Create it visible first, then hide.
    session.update_window(utility_id, utility.clone().with_visible(true)).unwrap();
    // xdg-toplevel configure sequence.
    let utility_surface = session.surface_id(utility_id).unwrap();
    let _ = session.inject_event(CompositorEvent::XdgToplevelConfigure {
        surface: utility_surface,
        width: 320,
        height: 200,
    });
    let _ = session.inject_event(CompositorEvent::XdgSurfaceConfigure {
        surface: utility_surface,
        serial: 11,
    });
    let _ = session.drain_actions();
    assert_eq!(
        session.backend().state().surface(utility_surface).unwrap().phase,
        SurfacePhase::Mapped
    );
    session.update_window(utility_id, utility.clone()).unwrap();
    assert!(session.window(utility_id).unwrap().surface.is_none());
    assert_eq!(
        session.backend().state().surface(utility_surface).unwrap().phase,
        SurfacePhase::Destroyed
    );
    // Re-show recycles the slot.
    let _ = session.drain_actions();
    session.update_window(utility_id, utility.clone().with_visible(true)).unwrap();
    let actions = session.drain_actions();
    assert!(actions.iter().any(|a| matches!(
        a,
        Action::CreateSurface { surface, recycled, .. } if *surface == utility_surface && *recycled
    )));
    // keep_mapped_when_hidden keeps the surface mapped while logically hidden.
    let kept = utility
        .with_instance("hotedge")
        .with_visible(true)
        .keep_mapped_when_hidden(true);
    let kept_id = session.add_window(kept).unwrap();
    let kept_surface = session.surface_id(kept_id).unwrap();
    let mut hotedge = session.window(kept_id).unwrap().config.clone();
    hotedge.visible = false;
    session.update_window(kept_id, hotedge).unwrap();
    let actions = session.drain_actions();
    assert!(!actions.iter().any(|a| matches!(a, Action::DestroySurface { .. })));
    assert_eq!(session.window(kept_id).unwrap().surface, Some(kept_surface));
    assert!(!session.window(kept_id).unwrap().visible);
    let _ = utility_key;
    let _ = session.backend().state().surface(utility_surface);
}

#[test]
fn multi_monitor_hotplug_move_and_remove() {
    let screens = vec![
        screen("DP-1", 1920, 1080, 1.0).primary(),
        screen("HDMI-A-1", 2560, 1440, 1.5),
    ];
    let config = KabutoConfig::default();
    let mut session = Session::headless();
    session.set_screens(screens.clone());
    setup_outputs(&mut session, &screens);
    let plan2 = kabuto_plan(&screens, &config);
    session.apply_plan(&plan2).unwrap();
    configure_all(&mut session);
    assert_eq!(session.windows().count(), 12);
    let _ = session.drain_actions();

    // Add a third output and re-apply the expanded plan: only new windows are
    // created; existing windows are untouched.
    let third = screen("eDP-1", 1280, 720, 1.0);
    session.add_screen(third.clone());
    let screens3 = vec![screens[0].clone(), screens[1].clone(), third];
    let plan3 = kabuto_plan(&screens3, &config);
    let ids = session.apply_plan(&plan3).unwrap();
    assert_eq!(ids.len(), 18);
    let actions = session.drain_actions();
    let creates = actions
        .iter()
        .filter(|a| matches!(a, Action::CreateSurface { .. }))
        .count();
    assert_eq!(creates, 6);
    assert!(!actions.iter().any(|a| matches!(a, Action::DestroySurface { .. })));
    assert_eq!(session.windows().count(), 18);
    assert_eq!(session.backend().state().active_surfaces().count(), 18);

    // Remove eDP-1 closing its windows; active surfaces fall back to 12.
    let removed = session
        .remove_screen("eDP-1", ScreenRemovalPolicy::RemoveWindows)
        .unwrap();
    assert_eq!(removed.len(), 6);
    assert_eq!(session.windows().count(), 12);
    assert_eq!(session.backend().state().active_surfaces().count(), 12);
    assert!(session.screen("eDP-1").is_none());

    // Move a floating/utility window to another output explicitly.
    let util = WindowConfig::for_role(WindowRole::Utility)
        .with_screen("HDMI-A-1")
        .with_instance("dialog")
        .with_size(300, 200);
    let util_id = session.add_window(util).unwrap();
    let _ = session.drain_actions();
    session.move_window(util_id, "DP-1").unwrap();
    let actions = session.drain_actions();
    let moved = session.window(util_id).unwrap();
    assert_eq!(moved.config.screen.as_deref(), Some("DP-1"));
    assert_eq!(moved.spec.output.as_deref(), Some("DP-1"));
    assert!((moved.spec.scale - 1.0).abs() < 1e-6);
    assert!(actions.iter().any(|a| matches!(
        a,
        Action::CreateSurface { config, .. } if config.output.as_deref() == Some("DP-1")
    )));
    // Moving again onto its current screen is a no-op.
    let _ = session.drain_actions();
    session.move_window(util_id, "DP-1").unwrap();
    assert!(session.drain_actions().is_empty());

    // remove_screen with MoveTo moves non-colliding windows and drops
    // colliding per-screen shell roles (HDMI bar vs existing DP bar).
    let removed = session
        .remove_screen("HDMI-A-1", ScreenRemovalPolicy::MoveTo("DP-1".into()))
        .unwrap();
    assert_eq!(removed.len(), 6);
    assert!(session.screen("HDMI-A-1").is_none());
    // The 6 HDMI shell windows collided with DP-1 windows and were closed;
    // only DP-1's 6 windows plus the moved utility remain.
    assert_eq!(session.windows().count(), 7);
    assert!(session.window(util_id).is_some());
    assert_eq!(
        session.window(util_id).unwrap().config.screen.as_deref(),
        Some("DP-1")
    );
    assert!(session
        .window_by_key(&WindowKey::new(
            WindowRole::Bar,
            Some("HDMI-A-1".to_string()),
            "bar",
        ))
        .is_none());
    assert!(session
        .window_by_key(&WindowKey::new(
            WindowRole::Bar,
            Some("DP-1".to_string()),
            "bar",
        ))
        .is_some());

    // Unknown outputs/configs fail cleanly.
    assert_eq!(
        session.set_fullscreen("missing", true),
        Err(SessionError::UnknownScreen("missing".into()))
    );
    assert!(matches!(
        session.add_window(
            WindowConfig::for_role(WindowRole::Utility)
                .with_screen("missing")
                .with_instance("x")
        ),
        Err(SessionError::UnknownScreen(_))
    ));
    assert_eq!(
        session.add_window(WindowConfig::for_role(WindowRole::Popup)),
        Err(SessionError::PopupRequiresParent)
    );
    let duplicate = session.window(util_id).unwrap().config.clone();
    assert!(matches!(
        session.add_window(duplicate),
        Err(SessionError::DuplicateWindow(_))
    ));
}

#[test]
fn frame_callbacks_scheduling_and_scale_events() {
    let screens = vec![screen("DP-1", 800, 600, 1.0).primary()];
    let plan = kabuto_plan(&screens, &KabutoConfig::default());
    let mut session = Session::headless();
    session.set_screens(screens);
    session.apply_plan(&plan).unwrap();
    let _ = session.drain_actions();
    let bar_id = window_id(&session, WindowRole::Bar, "DP-1", "bar");
    let bar_surface = session.surface_id(bar_id).unwrap();

    // Configure emits RequestFrame and marks a callback pending.
    let actions = session.inject_event(CompositorEvent::LayerConfigure {
        surface: bar_surface,
        serial: 1,
        width: 800,
        height: 40,
    });
    assert!(actions.contains(&Action::RequestFrame { surface: bar_surface }));
    assert!(session.backend().state().surface(bar_surface).unwrap().pending_frame);
    // Explicit request while pending is a no-op.
    assert!(!session.request_frame(bar_id).unwrap());
    assert!(session.drain_actions().is_empty());

    // FrameDone produces FrameReady and increments the session frame counter.
    let actions = session.inject_event(CompositorEvent::FrameDone { surface: bar_surface });
    assert!(actions.iter().any(|a| matches!(
        a,
        Action::FrameReady { surface, logical_size, buffer_size, .. }
            if *surface == bar_surface && *logical_size == (800, 40) && *buffer_size == (800, 40)
    )));
    assert_eq!(session.window(bar_id).unwrap().frames_presented, 1);
    assert_eq!(session.stats().frames_presented, 1);
    assert_eq!(session.frame_count(bar_id), 1);
    assert!(!session.backend().state().surface(bar_surface).unwrap().pending_frame);

    // A stray FrameDone does nothing; a fresh explicit request schedules one.
    let actions = session.inject_event(CompositorEvent::FrameDone { surface: bar_surface });
    assert!(!actions.iter().any(|a| matches!(a, Action::FrameReady { .. })));
    assert!(session.request_frame(bar_id).unwrap());
    let actions = session.drain_actions();
    assert!(actions.contains(&Action::RequestFrame { surface: bar_surface }));

    // Fractional scale event updates scale/buffer and requests a new frame.
    let _ = session.inject_event(CompositorEvent::FrameDone { surface: bar_surface });
    let _ = session.drain_actions();
    let actions = session.inject_event(CompositorEvent::FractionalScalePreferred {
        surface: bar_surface,
        numerator: 180,
    });
    assert!(actions.iter().any(|a| matches!(
        a,
        Action::AttachBuffer { surface, size } if *surface == bar_surface && *size == (1200, 60)
    )));
    assert!(actions.contains(&Action::RequestFrame { surface: bar_surface }));
    let snap = session
        .backend()
        .state()
        .surface(bar_surface)
        .unwrap()
        .scale_snapshot();
    assert!(snap.fractional);
    assert!((snap.effective_scale - 1.5).abs() < 1e-6);

    // Requesting a frame for an unknown/hidden window errors.
    assert_eq!(
        session.request_frame(kani_session::WindowId(9999)),
        Err(SessionError::UnknownWindow(kani_session::WindowId(9999)))
    );
}

#[test]
fn grace_close_and_flush_clean_up_everything() {
    let screens = vec![screen("DP-1", 1920, 1080, 1.0).primary()];
    let plan = kabuto_plan(&screens, &KabutoConfig::default());
    let mut session = Session::headless();
    session.set_screens(screens);
    session.apply_plan(&plan).unwrap();
    configure_all(&mut session);
    let bar_id = window_id(&session, WindowRole::Bar, "DP-1", "bar");
    let _ = session
        .open_popup(PopupRequest::new(bar_id, 200, 150).grab(true))
        .unwrap();
    let _ = session.drain_actions();
    assert_eq!(session.popup_count(), 1);
    assert_eq!(session.backend().state().active_surfaces().count(), 6);

    session.shutdown().unwrap();
    let actions = session.drain_actions();
    assert!(actions.iter().any(|a| matches!(a, Action::DestroyPopup { .. })));
    assert!(actions.iter().any(|a| matches!(a, Action::DestroySurface { .. })));
    assert_eq!(session.windows().count(), 0);
    assert_eq!(session.popup_count(), 0);
    assert_eq!(session.backend().state().active_surfaces().count(), 0);
    assert_eq!(session.backend().state().pool().in_use_count(), 0);
    // Shutdown is idempotent.
    session.shutdown().unwrap();
    session.flush().unwrap();
    // The daemon trait exposes surface/work queries to frontends.
    assert_eq!(session.screen_names(), vec!["DP-1".to_string()]);
    assert_eq!(session.window_surface(bar_id), None);
    assert_eq!(session.popup_count(), 0);
}

/// Minimal mock backend to verify the trait is implementable outside the
/// crate and that the session applies planned actions through it.
#[derive(Default)]
struct CountingBackend {
    next_surface: u64,
    next_popup: u64,
    live_surfaces: BTreeSet<SurfaceId>,
    live_popups: BTreeSet<PopupId>,
    phases: std::collections::BTreeMap<SurfaceId, SurfacePhase>,
    input_regions: std::collections::BTreeMap<SurfaceId, InputRegion>,
    flushes: u32,
    events: Vec<CompositorEvent>,
}

impl WindowBackend for CountingBackend {
    fn create_surface(&mut self, _spec: WindowSpec) -> Result<SurfaceId, BackendError> {
        self.next_surface += 1;
        let id = SurfaceId(self.next_surface);
        self.live_surfaces.insert(id);
        self.phases.insert(id, SurfacePhase::PendingInitialConfigure);
        Ok(id)
    }

    fn reload_surface(&mut self, surface: SurfaceId, _spec: WindowSpec) -> Result<(), BackendError> {
        if !self.live_surfaces.contains(&surface) {
            return Err(BackendError::State(kani_wayland::StateError::UnknownSurface(surface)));
        }
        Ok(())
    }

    fn close_surface(&mut self, surface: SurfaceId) -> Result<(), BackendError> {
        self.live_surfaces.remove(&surface);
        self.phases.insert(surface, SurfacePhase::Destroyed);
        Ok(())
    }

    fn set_input_region(
        &mut self,
        surface: SurfaceId,
        region: InputRegion,
    ) -> Result<(), BackendError> {
        self.input_regions.insert(surface, region);
        Ok(())
    }

    fn create_popup(&mut self, _spec: kani_wayland::PopupSpec) -> Result<PopupId, BackendError> {
        self.next_popup += 1;
        let id = PopupId(self.next_popup);
        self.live_popups.insert(id);
        Ok(id)
    }

    fn close_popup(&mut self, popup: PopupId) -> Result<(), BackendError> {
        self.live_popups.remove(&popup);
        Ok(())
    }

    fn request_frame(&mut self, _surface: SurfaceId) -> Result<bool, BackendError> {
        Ok(true)
    }

    fn inject_event(&mut self, event: CompositorEvent) -> Vec<Action> {
        self.events.push(event);
        Vec::new()
    }

    fn flush(&mut self) -> Result<(), BackendError> {
        self.flushes += 1;
        Ok(())
    }
}

#[test]
fn custom_backend_receives_plan_actions_and_flush() {
    let screens = vec![screen("DP-1", 1920, 1080, 1.0).primary()];
    let plan = kabuto_plan(&screens, &KabutoConfig::default());
    let mut session = Session::new(CountingBackend::default());
    session.set_screens(screens);
    session.apply_plan(&plan).unwrap();
    assert_eq!(session.backend().live_surfaces.len(), 6);
    assert_eq!(session.backend().input_regions.len(), 1); // notch mask only
    let bar_id = window_id(&session, WindowRole::Bar, "DP-1", "bar");
    let bar_surface = session.surface_id(bar_id).unwrap();
    // Explicitly setting an input mask reaches the backend.
    let mut bar = session.window(bar_id).unwrap().config.clone();
    bar.mask = Some(InputRegion::Empty);
    session.update_window(bar_id, bar).unwrap();
    assert_eq!(
        session.backend().input_regions.get(&bar_surface),
        Some(&InputRegion::Empty)
    );
    let _ = session
        .open_popup(PopupRequest::new(bar_id, 100, 100).grab(true))
        .unwrap();
    assert_eq!(session.backend().live_popups.len(), 1);
    session.shutdown().unwrap();
    assert!(session.backend().live_surfaces.is_empty());
    assert!(session.backend().live_popups.is_empty());
    assert_eq!(session.backend().flushes, 1);
}

#[test]
fn wayland_adapter_is_compile_checked_without_connecting() {
    // Reference the live adapter without calling connect(): tests must never
    // touch the real Wayland session.
    let _connect: fn() -> Result<WaylandAdapter, kani_wayland::ClientError> =
        WaylandAdapter::connect;
    let _connect_fn: fn() -> Result<WaylandAdapter, kani_wayland::ClientError> =
        kani_session::connect_wayland_session;
    let _from_client: fn(kani_wayland::WaylandClient) -> WaylandAdapter =
        WaylandAdapter::from_client;
    // Presentation state constructor is available for frontends.
    let pres = PresentationState {
        fullscreen_outputs: BTreeSet::from(["DP-1".to_string()]),
        game_mode: false,
    };
    assert!(pres.fullscreen_outputs.contains("DP-1"));
    // A plan can be built from scratch too.
    let mut plan = SessionPlan::new();
    plan.push(
        WindowConfig::for_role(WindowRole::Bar)
            .with_screen("DP-1")
            .with_size(1920, 40),
    );
    assert_eq!(plan.keys()[0].role, WindowRole::Bar);
    assert_eq!(plan.len(), 1);
}
