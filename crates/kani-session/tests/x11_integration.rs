use kani_session::x11::{X11SessionAdapter, window_spec_from_config};
use kani_session::{SessionPlan, WindowConfig, WindowRole};
use kani_wayland::x11::{WindowType, X11State};
use kani_wayland::{Anchors, Margins};

#[test]
fn session_window_config_converts_to_x11_window_spec() {
    let bar = WindowConfig::for_role(WindowRole::Bar)
        .with_size(0, 36)
        .with_anchors(Anchors::TOP | Anchors::LEFT | Anchors::RIGHT)
        .with_margins(Margins {
            top: 4,
            bottom: 0,
            left: 8,
            right: 12,
        })
        .with_namespace("panel");
    let spec = window_spec_from_config(&bar, Some((1920, 1080)));
    assert_eq!((spec.x, spec.y), (8, 4));
    assert_eq!((spec.width, spec.height), (1900, 36));
    assert!(spec.override_redirect);
    assert_eq!(spec.window_type, WindowType::Dock);
    assert_eq!(spec.class_name.as_deref(), Some("panel"));
    assert_eq!(spec.title.as_deref(), Some("panel"));
    assert!(spec.apply_window_type);

    let dock = WindowConfig::for_role(WindowRole::Dock)
        .with_size(0, 48)
        .with_anchors(Anchors::BOTTOM | Anchors::LEFT | Anchors::RIGHT);
    let spec = window_spec_from_config(&dock, Some((1280, 720)));
    assert_eq!(spec.y, 720 - 48);
    assert_eq!(spec.width, 1280);

    let wallpaper = WindowConfig::for_role(WindowRole::Wallpaper);
    let spec = window_spec_from_config(&wallpaper, Some((2560, 1440)));
    assert_eq!((spec.width, spec.height), (2560, 1440));
    assert_eq!(spec.window_type, WindowType::Desktop);

    let floating = WindowConfig::for_role(WindowRole::Floating)
        .with_size(640, 480)
        .with_focusable(true)
        .with_namespace("dialog");
    let spec = window_spec_from_config(&floating, Some((1920, 1080)));
    assert_eq!((spec.width, spec.height), (640, 480));
    assert!(!spec.override_redirect);
    assert_eq!(spec.window_type, WindowType::Normal);
}

#[test]
fn session_plan_order_and_adapter_type_are_exposed_headlessly() {
    let plan = SessionPlan::from_windows(vec![
        WindowConfig::for_role(WindowRole::Bar).with_size(0, 32),
        WindowConfig::for_role(WindowRole::Dock).with_size(0, 48),
    ]);
    assert_eq!(plan.windows.len(), 2);
    // Compile-time check that adapter and state types are exported without
    // opening a display.
    fn _check(_: fn(kani_wayland::x11::X11Session) -> X11SessionAdapter) {}
    let _ = X11State::new();
}
