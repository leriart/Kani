//! Minimal Kabuto-style shell profile: turns a plain configuration plus a
//! list of screens into a deterministic [`SessionPlan`].

use kani_wayland::{Anchors, InputRegion, KeyboardInteractivity, Layer, Margins, Rect};

use crate::model::{ScreenInfo, SessionPlan, WindowConfig, WindowRole};

/// Plain configuration for the minimal Kabuto window profile.
#[derive(Debug, Clone, PartialEq)]
pub struct KabutoConfig {
    pub bar_height: u32,
    pub dock_height: u32,
    pub corner_size: u32,
    pub notch_width: u32,
    pub notch_height: u32,
    pub bar_layer: Layer,
    pub dock_layer: Layer,
    pub wallpaper_layer: Layer,
    pub bar_namespace: String,
    pub dock_namespace: String,
    pub wallpaper_namespace: String,
    pub corner_namespace: String,
    pub notch_namespace: String,
    pub visualizer_embedded: bool,
    pub visualizer_height: u32,
    pub include_bar: bool,
    pub include_dock: bool,
    pub include_wallpaper: bool,
    pub include_corners: bool,
    pub include_notch: bool,
}

impl Default for KabutoConfig {
    fn default() -> Self {
        Self {
            bar_height: 40,
            dock_height: 52,
            corner_size: 12,
            notch_width: 52,
            notch_height: 40,
            bar_layer: Layer::Top,
            // Kabuto raises bar/dock above active fullscreen windows in the
            // real shell; the minimal profile keeps bar on Top and dock on
            // Overlay and both are configurable.
            dock_layer: Layer::Overlay,
            wallpaper_layer: Layer::Background,
            bar_namespace: "panel".to_string(),
            dock_namespace: "dock".to_string(),
            wallpaper_namespace: "wallpaper".to_string(),
            corner_namespace: "corner".to_string(),
            notch_namespace: "notch".to_string(),
            visualizer_embedded: true,
            visualizer_height: 80,
            include_bar: true,
            include_dock: true,
            include_wallpaper: true,
            include_corners: true,
            include_notch: true,
        }
    }
}

impl KabutoConfig {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_wallpaper_layer(mut self, layer: Layer) -> Self {
        self.wallpaper_layer = layer;
        self
    }

    pub fn with_dock_layer(mut self, layer: Layer) -> Self {
        self.dock_layer = layer;
        self
    }

    pub fn with_bar_layer(mut self, layer: Layer) -> Self {
        self.bar_layer = layer;
        self
    }

    pub fn with_embedded_visualizer(mut self, embedded: bool) -> Self {
        self.visualizer_embedded = embedded;
        self
    }
}

/// Build the typical Kabuto window plan for `screens`.
///
/// Per screen the default plan contains:
/// - bar: top anchored `PanelWindow` with namespace `panel`, layer Top,
///   height `bar_height`, exclusive zone `bar_height`;
/// - dock: bottom anchored `PanelWindow` with namespace `dock`, layer
///   Overlay (configurable Top), height `dock_height`, exclusive zone
///   `dock_height`;
/// - wallpaper: full-output background surface with namespace `wallpaper`,
///   layer Background or Bottom, exclusive zone `-1` (click-through);
/// - visualizer: embedded in the wallpaper surface unless
///   `visualizer_embedded == false`, in which case a separate Bottom-layer
///   click-through surface is created;
/// - corners: two click-through overlay strips (`corner-top`, `corner-bottom`)
///   with namespace `corner`;
/// - notch: top overlay surface with namespace `notch` and a centered hit
///   mask; the rest of the screen passes through.
pub fn kabuto_plan(screens: &[ScreenInfo], config: &KabutoConfig) -> SessionPlan {
    let mut plan = SessionPlan::new();
    for screen in screens {
        let name = screen.name.as_str();
        let (w, h) = (screen.width, screen.height);

        if config.include_bar {
            let bar = WindowConfig::for_role(WindowRole::Bar)
                .with_screen(name)
                .with_instance("bar")
                .with_namespace(&config.bar_namespace)
                .with_layer(config.bar_layer)
                .with_anchors(Anchors::TOP | Anchors::LEFT | Anchors::RIGHT)
                .with_size(w, config.bar_height)
                .with_margins(Margins::ZERO)
                .with_exclusive_zone(Some(config.bar_height as i32))
                .with_keyboard_interactivity(KeyboardInteractivity::None)
                .with_focusable(false)
                .with_visible(true);
            plan.push(bar);
        }

        if config.include_dock {
            let dock = WindowConfig::for_role(WindowRole::Dock)
                .with_screen(name)
                .with_instance("dock")
                .with_namespace(&config.dock_namespace)
                .with_layer(config.dock_layer)
                .with_anchors(Anchors::BOTTOM | Anchors::LEFT | Anchors::RIGHT)
                .with_size(w, config.dock_height)
                .with_margins(Margins::ZERO)
                .with_exclusive_zone(Some(config.dock_height as i32))
                .with_keyboard_interactivity(KeyboardInteractivity::None)
                .with_focusable(false)
                .with_visible(true);
            plan.push(dock);
        }

        if config.include_wallpaper {
            let wallpaper = WindowConfig::for_role(WindowRole::Wallpaper)
                .with_screen(name)
                .with_instance("wallpaper")
                .with_namespace(&config.wallpaper_namespace)
                .with_layer(config.wallpaper_layer)
                .with_anchors(Anchors::ALL)
                .with_size(w, h)
                .with_exclusive_zone(Some(-1))
                .with_keyboard_interactivity(KeyboardInteractivity::None)
                .with_focusable(false)
                .with_mask(InputRegion::Empty)
                .with_click_through(true)
                .with_visible(true)
                .keep_mapped_when_hidden(true);
            plan.push(wallpaper);

            if !config.visualizer_embedded {
                let visualizer = WindowConfig::for_role(WindowRole::Visualizer)
                    .with_screen(name)
                    .with_instance("visualizer")
                    .with_layer(Layer::Bottom)
                    .with_anchors(Anchors::BOTTOM | Anchors::LEFT | Anchors::RIGHT)
                    .with_size(w, config.visualizer_height)
                    .with_exclusive_zone(Some(0))
                    .with_keyboard_interactivity(KeyboardInteractivity::None)
                    .with_focusable(false)
                    .with_mask(InputRegion::Empty)
                    .with_click_through(true)
                    .with_visible(true)
                    .keep_mapped_when_hidden(true);
                plan.push(visualizer);
            }
        }

        if config.include_corners && config.corner_size > 0 {
            for (instance, anchors) in [
                ("corner-top", Anchors::TOP | Anchors::LEFT | Anchors::RIGHT),
                (
                    "corner-bottom",
                    Anchors::BOTTOM | Anchors::LEFT | Anchors::RIGHT,
                ),
            ] {
                let corner = WindowConfig::for_role(WindowRole::ScreenCorner)
                    .with_screen(name)
                    .with_instance(instance)
                    .with_namespace(&config.corner_namespace)
                    .with_layer(Layer::Overlay)
                    .with_anchors(anchors)
                    .with_size(w, config.corner_size)
                    .with_exclusive_zone(Some(0))
                    .with_keyboard_interactivity(KeyboardInteractivity::None)
                    .with_focusable(false)
                    .with_mask(InputRegion::Empty)
                    .with_click_through(true)
                    .with_visible(true);
                plan.push(corner);
            }
        }

        if config.include_notch && config.notch_width > 0 && config.notch_height > 0 {
            let centered_left = w.saturating_sub(config.notch_width) / 2;
            let hit_rect = Rect::new(
                centered_left as i32,
                0,
                config.notch_width as i32,
                config.notch_height as i32,
            );
            let notch = WindowConfig::for_role(WindowRole::Notch)
                .with_screen(name)
                .with_instance("notch")
                .with_namespace(&config.notch_namespace)
                .with_layer(Layer::Overlay)
                .with_anchors(Anchors::TOP | Anchors::LEFT | Anchors::RIGHT)
                .with_size(w, config.notch_height)
                .with_margins(Margins::ZERO)
                .with_exclusive_zone(Some(0))
                .with_keyboard_interactivity(KeyboardInteractivity::None)
                .with_focusable(false)
                .with_mask(InputRegion::Rects(vec![hit_rect]))
                .with_visible(true);
            plan.push(notch);
        }
    }
    plan
}
