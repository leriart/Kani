//! Conversions from `kani-shell` Quickshell window models to the plain
//! `kani-wayland` spec types and session configs.

use kani_shell::window::{
    Anchors as ShellAnchors, FloatingWindow, Gravity, KeyboardInteractivity as ShellKeyboard,
    Layer as ShellLayer, Margins as ShellMargins, PanelWindow, PopupSpec as ShellPopupSpec,
    PopupWindow, WindowSpec as ShellWindowSpec,
};
use kani_wayland::{
    Anchors, ConstraintAdjustment, Gravity as PopupGravity, InputRegion, KeyboardInteractivity,
    Layer, Margins, PopupSpec, SurfaceId, WindowSpec, Anchor as PopupAnchor,
};

use crate::model::{
    normalize_exclusive_zone, region_to_input_region, ExclusionMode, WindowConfig, WindowRole,
};

/// Convert the Quickshell `Gravity` enum to the xdg-positioner anchor point.
pub fn popup_anchor_from_gravity(gravity: Gravity) -> PopupAnchor {
    match gravity {
        Gravity::None => PopupAnchor::None,
        Gravity::Top => PopupAnchor::Top,
        Gravity::Bottom => PopupAnchor::Bottom,
        Gravity::Left => PopupAnchor::Left,
        Gravity::Right => PopupAnchor::Right,
        Gravity::TopLeft => PopupAnchor::TopLeft,
        Gravity::TopRight => PopupAnchor::TopRight,
        Gravity::BottomLeft => PopupAnchor::BottomLeft,
        Gravity::BottomRight => PopupAnchor::BottomRight,
    }
}

/// Convert the Quickshell `Gravity` enum to xdg-positioner popup gravity.
pub fn popup_gravity_from_gravity(gravity: Gravity) -> PopupGravity {
    match gravity {
        Gravity::None => PopupGravity::None,
        Gravity::Top => PopupGravity::Top,
        Gravity::Bottom => PopupGravity::Bottom,
        Gravity::Left => PopupGravity::Left,
        Gravity::Right => PopupGravity::Right,
        Gravity::TopLeft => PopupGravity::TopLeft,
        Gravity::TopRight => PopupGravity::TopRight,
        Gravity::BottomLeft => PopupGravity::BottomLeft,
        Gravity::BottomRight => PopupGravity::BottomRight,
    }
}

pub fn layer_from_shell(layer: ShellLayer) -> Layer {
    match layer {
        ShellLayer::Background => Layer::Background,
        ShellLayer::Bottom => Layer::Bottom,
        ShellLayer::Top => Layer::Top,
        ShellLayer::Overlay => Layer::Overlay,
    }
}

pub fn layer_to_shell(layer: Layer) -> ShellLayer {
    match layer {
        Layer::Background => ShellLayer::Background,
        Layer::Bottom => ShellLayer::Bottom,
        Layer::Top => ShellLayer::Top,
        Layer::Overlay => ShellLayer::Overlay,
    }
}

pub fn anchors_from_shell(anchors: ShellAnchors) -> Anchors {
    Anchors::from_bits_truncate(anchors.to_bits())
}

pub fn anchors_to_shell(anchors: Anchors) -> ShellAnchors {
    ShellAnchors::from_bits_truncate(anchors.bits())
}

pub fn margins_from_shell(margins: ShellMargins) -> Margins {
    Margins::new(margins.top, margins.right, margins.bottom, margins.left)
}

pub fn margins_to_shell(margins: Margins) -> ShellMargins {
    ShellMargins {
        top: margins.top,
        bottom: margins.bottom,
        left: margins.left,
        right: margins.right,
    }
}

pub fn keyboard_from_shell(mode: ShellKeyboard) -> KeyboardInteractivity {
    match mode {
        ShellKeyboard::None => KeyboardInteractivity::None,
        ShellKeyboard::Exclusive => KeyboardInteractivity::Exclusive,
        ShellKeyboard::OnDemand => KeyboardInteractivity::OnDemand,
    }
}

pub fn keyboard_to_shell(mode: KeyboardInteractivity) -> ShellKeyboard {
    match mode {
        KeyboardInteractivity::None => ShellKeyboard::None,
        KeyboardInteractivity::Exclusive => ShellKeyboard::Exclusive,
        KeyboardInteractivity::OnDemand => ShellKeyboard::OnDemand,
    }
}

/// Convert a plain `kani_shell::window::WindowSpec` (for example the result
/// of `PanelWindow::to_spec()` or `FloatingWindow::to_spec()`) into the
/// platform `kani_wayland::WindowSpec`.
pub fn wayland_spec_from_shell(spec: &ShellWindowSpec) -> WindowSpec {
    WindowSpec {
        layer: layer_from_shell(spec.layer),
        namespace: spec.namespace.clone(),
        anchors: anchors_from_shell(spec.anchors),
        size: spec.size,
        margins: margins_from_shell(spec.margins),
        exclusive_zone: spec.exclusive_zone.map(normalize_exclusive_zone),
        keyboard_interactivity: keyboard_from_shell(spec.keyboard_interactivity),
        output: spec.output.clone(),
        scale: spec.scale,
        xdg: spec.xdg_role,
    }
}

pub fn shell_spec_from_wayland(spec: &WindowSpec) -> ShellWindowSpec {
    ShellWindowSpec {
        layer: layer_to_shell(spec.layer),
        namespace: spec.namespace.clone(),
        anchors: anchors_to_shell(spec.anchors),
        size: spec.size,
        margins: margins_to_shell(spec.margins),
        exclusive_zone: spec.exclusive_zone,
        keyboard_interactivity: keyboard_to_shell(spec.keyboard_interactivity),
        output: spec.output.clone(),
        scale: spec.scale,
        background: String::from("transparent"),
        focusable: !matches!(
            spec.keyboard_interactivity,
            KeyboardInteractivity::None
        ),
        visible: true,
        mask: None,
        xdg_role: spec.xdg,
    }
}

/// Convert a `PanelWindow` to the Wayland spec plus its resolved input mask.
pub fn panel_to_wayland(panel: &PanelWindow) -> (WindowSpec, InputRegion) {
    let shell = panel.to_spec();
    let mask = shell
        .mask
        .as_ref()
        .map(region_to_input_region)
        .unwrap_or_else(|| {
            let namespace = &shell.namespace;
            let class = kani_wayland::NamespaceClass::from_namespace(namespace);
            if class.click_through_by_default() {
                InputRegion::Empty
            } else {
                InputRegion::Full
            }
        });
    (wayland_spec_from_shell(&shell), mask)
}

/// Convert a `FloatingWindow` to the Wayland spec (xdg utility role).
pub fn floating_to_wayland(floating: &FloatingWindow) -> WindowSpec {
    wayland_spec_from_shell(&floating.to_spec())
}

/// Convert a shell `PopupSpec` (with anchor rect/gravity/offset/grab) into a
/// `kani_wayland::PopupSpec` attached to `parent`.
///
/// Both the full xdg-positioner description (anchor rect, anchor point,
/// gravity, offset, slide/flip/resize constraint adjustment) and the legacy
/// `position` offset are populated.
pub fn popup_spec_from_shell(parent: SurfaceId, spec: &ShellPopupSpec) -> PopupSpec {
    let position = popup_position(spec);
    let mut popup = PopupSpec {
        parent,
        width: spec.width,
        height: spec.height,
        position,
        grab: spec.grab,
        focusable: spec.focusable,
        anchor_rect: (
            spec.anchor_x,
            spec.anchor_y,
            spec.anchor_width,
            spec.anchor_height,
        ),
        anchor: popup_anchor_from_gravity(spec.anchor_gravity),
        gravity: popup_gravity_from_gravity(spec.popup_gravity),
        offset: (spec.offset_x, spec.offset_y),
        constraint_adjustment: ConstraintAdjustment::SLIDE_X
            | ConstraintAdjustment::SLIDE_Y
            | ConstraintAdjustment::FLIP_X
            | ConstraintAdjustment::FLIP_Y
            | ConstraintAdjustment::RESIZE_X
            | ConstraintAdjustment::RESIZE_Y,
        reactive: false,
    };
    if popup.anchor == PopupAnchor::None
        && popup.gravity == PopupGravity::None
        && popup.anchor_rect == (0, 0, 0, 0)
    {
        // Preserve the legacy fixed anchor/gravity pair for specs that do not
        // specify any xdg anchor data.
        popup.anchor = PopupAnchor::BottomLeft;
        popup.gravity = PopupGravity::BottomRight;
        popup.offset = position;
    }
    popup
}

/// Convert a `PopupWindow` to the Wayland popup spec.
pub fn popup_window_to_wayland(parent: SurfaceId, popup: &PopupWindow) -> PopupSpec {
    popup_spec_from_shell(parent, &popup.spec)
}

/// Compute the position offset of a shell popup anchor rect.
pub fn popup_position(spec: &ShellPopupSpec) -> (i32, i32) {
    let mut x = spec.anchor_x + spec.offset_x;
    let mut y = spec.anchor_y + spec.offset_y;
    // Anchor rect is relative to the parent; when the popup grows left/up,
    // offset it by the popup dimensions so it opens on the requested side.
    if matches!(
        spec.popup_gravity,
        Gravity::Left | Gravity::TopLeft | Gravity::BottomLeft
    ) {
        x -= spec.width as i32;
    }
    if matches!(
        spec.popup_gravity,
        Gravity::Top | Gravity::TopLeft | Gravity::TopRight
    ) {
        y -= spec.height as i32;
    }
    (x, y)
}

/// Build a session config from a `PanelWindow` model.
pub fn window_config_from_panel(panel: &PanelWindow, screen: Option<&str>) -> WindowConfig {
    let (spec, input) = panel_to_wayland(panel);
    let role = WindowRole::from_namespace(&spec.namespace).unwrap_or(WindowRole::Bar);
    let mut config = WindowConfig::from_wayland_spec(role, &spec);
    config.screen = screen.map(str::to_string).or_else(|| spec.output.clone());
    config.focusable = panel.focusable;
    config.visible = panel.visible;
    config.mask = Some(input);
    config.exclusion_mode = match panel.exclusion_mode {
        kani_shell::window::ExclusionMode::Normal => ExclusionMode::Normal,
        kani_shell::window::ExclusionMode::Ignore => ExclusionMode::Ignore,
    };
    config
}

/// Build a session config from a `FloatingWindow` model.
pub fn window_config_from_floating(floating: &FloatingWindow) -> WindowConfig {
    let spec = floating_to_wayland(floating);
    let mut config = WindowConfig::from_wayland_spec(WindowRole::Floating, &spec);
    config.margins = margins_from_shell(floating.to_spec().margins);
    config.focusable = floating.focusable;
    config.visible = floating.visible;
    config
}

/// Build a session config from a raw `kani_wayland::WindowSpec`.
pub fn window_config_from_wayland_spec(role: WindowRole, spec: &WindowSpec) -> WindowConfig {
    WindowConfig::from_wayland_spec(role, spec)
}
