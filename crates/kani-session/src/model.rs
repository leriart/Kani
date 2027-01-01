//! Pure session model: window roles, per-output window configuration, input
//! masks and KWin-inspired click-through rules.

use std::collections::BTreeMap;

use kani_shell::window::{Gravity, VariantOption, Variants};
use kani_wayland::{
    Anchors, InputRegion, KeyboardInteractivity, Layer, Margins, NamespaceClass, Rect, WindowSpec,
};

/// Logical window role in a shell session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum WindowRole {
    /// Top bar / status panel (`namespace = "panel"`).
    Bar,
    /// Application dock (`namespace = "dock"`).
    Dock,
    /// Desktop wallpaper / background layer (`namespace = "wallpaper"`).
    Wallpaper,
    /// Audio visualizer (usually embedded in the wallpaper surface).
    Visualizer,
    /// Rounded screen-corner overlay (`namespace = "corner"`).
    ScreenCorner,
    /// Notch / edge handle overlay (`namespace = "notch"`).
    Notch,
    /// Context menu / tooltip xdg popup (`namespace = "popup"`).
    Popup,
    /// Free-standing utility / dialog window (`namespace = "utility"`).
    Utility,
    /// Floating window alias with utility protocol role.
    Floating,
    /// Modal session-lock overlay (ext-session-lock surface rendered as an
    /// overlay layer window in the shell host).
    SessionLock,
}

impl WindowRole {
    pub const ALL: [WindowRole; 10] = [
        WindowRole::Bar,
        WindowRole::Dock,
        WindowRole::Wallpaper,
        WindowRole::Visualizer,
        WindowRole::ScreenCorner,
        WindowRole::Notch,
        WindowRole::Popup,
        WindowRole::Utility,
        WindowRole::Floating,
        WindowRole::SessionLock,
    ];

    /// Default namespace for the role.
    pub const fn namespace(self) -> &'static str {
        match self {
            WindowRole::Bar => "panel",
            WindowRole::Dock => "dock",
            WindowRole::Wallpaper => "wallpaper",
            WindowRole::Visualizer => "visualizer",
            WindowRole::ScreenCorner => "corner",
            WindowRole::Notch => "notch",
            WindowRole::Popup => "popup",
            WindowRole::Utility | WindowRole::Floating => "utility",
            WindowRole::SessionLock => "session-lock",
        }
    }

    /// Default instance identifier within a screen.
    pub const fn default_instance(self) -> &'static str {
        match self {
            WindowRole::Bar => "bar",
            WindowRole::Dock => "dock",
            WindowRole::Wallpaper => "wallpaper",
            WindowRole::Visualizer => "visualizer",
            WindowRole::ScreenCorner => "corner",
            WindowRole::Notch => "notch",
            WindowRole::Popup => "popup",
            WindowRole::Utility => "utility",
            WindowRole::Floating => "floating",
            WindowRole::SessionLock => "session-lock",
        }
    }

    pub fn from_namespace(namespace: &str) -> Option<Self> {
        if namespace.trim().eq_ignore_ascii_case("session-lock") {
            return Some(WindowRole::SessionLock);
        }
        match NamespaceClass::from_namespace(namespace) {
            NamespaceClass::Panel => Some(WindowRole::Bar),
            NamespaceClass::Dock => Some(WindowRole::Dock),
            NamespaceClass::Wallpaper => Some(WindowRole::Wallpaper),
            NamespaceClass::Visualizer => Some(WindowRole::Visualizer),
            NamespaceClass::Corner => Some(WindowRole::ScreenCorner),
            NamespaceClass::Notch => Some(WindowRole::Notch),
            NamespaceClass::Popup => Some(WindowRole::Popup),
            NamespaceClass::Utility => Some(WindowRole::Utility),
            _ => None,
        }
    }

    /// xdg windows (utility/floating) use the xdg-shell protocol role.
    pub const fn is_xdg(self) -> bool {
        matches!(self, WindowRole::Utility | WindowRole::Floating)
    }

    /// Roles whose animation work pauses when a fullscreen window or Game
    /// Mode covers their output.
    pub const fn pauses_on_fullscreen(self) -> bool {
        matches!(self, WindowRole::Wallpaper | WindowRole::Visualizer)
    }

    /// Roles hidden while Game Mode is active (shell chrome and transient
    /// utility surfaces; the wallpaper stays mapped but paused).
    pub const fn hidden_in_game_mode(self) -> bool {
        !matches!(self, WindowRole::Wallpaper | WindowRole::Visualizer)
    }
}

/// Stable logical key of a planned window.  Reloading a plan with the same
/// keys updates windows in place instead of leaking new surfaces.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct WindowKey {
    pub role: WindowRole,
    pub screen: Option<String>,
    pub instance: String,
}

impl WindowKey {
    pub fn new(role: WindowRole, screen: Option<String>, instance: impl Into<String>) -> Self {
        Self {
            role,
            screen,
            instance: instance.into(),
        }
    }
}

/// One physical output known to the session.
#[derive(Debug, Clone, PartialEq)]
pub struct ScreenInfo {
    /// Output connector name (`DP-1`, `HDMI-A-1`, ...).
    pub name: String,
    /// Logical width in surface-local pixels.
    pub width: u32,
    /// Logical height in surface-local pixels.
    pub height: u32,
    /// Device pixel ratio / scale factor (`1.0`, `1.5`, ...).
    pub scale: f32,
    /// Preferred/primary output hint.
    pub primary: bool,
}

impl ScreenInfo {
    pub fn new(name: impl Into<String>, width: u32, height: u32, scale: f32) -> Self {
        Self {
            name: name.into(),
            width,
            height,
            scale,
            primary: false,
        }
    }

    pub fn primary(mut self) -> Self {
        self.primary = true;
        self
    }

    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }
}

/// Normalize an exclusive-zone request to the layer-shell protocol range.
///
/// Quickshell/Kabuto uses `-2` as an alias for "ignore bar/dock exclusive
/// zones"; `zwlr_layer_surface_v1` and `kani_wayland::WindowSpec::resolve`
/// accept any negative value as "stretch over reserved space" but reject
/// values below `-1`, so the conversion clamps to `-1`.
pub const fn normalize_exclusive_zone(zone: i32) -> i32 {
    if zone < -1 { -1 } else { zone }
}

/// Convert a `kani_shell::Region` mask into a `kani_wayland::InputRegion`.
pub fn region_to_input_region(region: &kani_shell::window::Region) -> InputRegion {
    let rects: Vec<Rect> = region
        .rects
        .iter()
        .filter(|&&(_, _, w, h)| w > 0 && h > 0)
        .map(|&(x, y, w, h)| Rect::new(x, y, w, h))
        .collect();
    if rects.is_empty() {
        InputRegion::Empty
    } else {
        InputRegion::Rects(rects)
    }
}

/// How a surface's exclusive zone is interpreted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ExclusionMode {
    /// Normal layer-shell behaviour: positive zones reserve screen space.
    #[default]
    Normal,
    /// Ignore requested exclusive zones (`exclusive_zone = 0`).
    Ignore,
}

/// Full configuration of one logical window owned by the session.
#[derive(Debug, Clone, PartialEq)]
pub struct WindowConfig {
    pub role: WindowRole,
    /// Output connector name; `None` lets the compositor pick (floating).
    pub screen: Option<String>,
    /// Explicit xdg utility role (false keeps namespace `utility` as layer).
    pub xdg: bool,
    /// Instance discriminator within `(role, screen)`, e.g. `corner-top`.
    pub instance: String,
    pub namespace: String,
    pub layer: Layer,
    pub anchors: Anchors,
    pub size: Option<(u32, u32)>,
    pub margins: Margins,
    pub exclusive_zone: Option<i32>,
    /// Whether `exclusive_zone` is honoured or ignored.
    pub exclusion_mode: ExclusionMode,
    pub keyboard_interactivity: KeyboardInteractivity,
    pub focusable: bool,
    /// Requested visibility (before fullscreen/Game Mode gates).
    pub visible: bool,
    /// Explicit input mask. `None` uses the role/namespace click-through rule.
    pub mask: Option<InputRegion>,
    /// Optional override of the automatic click-through decision.
    pub click_through: Option<bool>,
    /// Base scale override; `None` follows the screen scale.
    pub scale: Option<f32>,
    /// Keep the Wayland surface mapped when hidden (hot-edge panels).
    pub keep_mapped_when_hidden: bool,
    /// Pause animation work when the output is fullscreen or Game Mode is on.
    pub pause_on_fullscreen: bool,
    /// Unmap/hide the surface while Game Mode is active.
    pub hide_in_game_mode: bool,
    /// Unmap/hide the surface when its output has a fullscreen window.
    pub hide_on_fullscreen: bool,
}

impl WindowConfig {
    /// Default configuration for a role, with valid non-zero dimensions where
    /// the role needs one.
    pub fn for_role(role: WindowRole) -> Self {
        let (namespace, layer, anchors, size, exclusive_zone, keyboard, focusable) = match role {
            WindowRole::Bar => (
                "panel",
                Layer::Top,
                Anchors::TOP | Anchors::LEFT | Anchors::RIGHT,
                Some((0, 40)),
                Some(0),
                KeyboardInteractivity::None,
                false,
            ),
            WindowRole::Dock => (
                "dock",
                Layer::Top,
                Anchors::BOTTOM | Anchors::LEFT | Anchors::RIGHT,
                Some((0, 52)),
                Some(0),
                KeyboardInteractivity::None,
                false,
            ),
            WindowRole::Wallpaper => (
                "wallpaper",
                Layer::Background,
                Anchors::ALL,
                Some((0, 0)),
                Some(-1),
                KeyboardInteractivity::None,
                false,
            ),
            WindowRole::Visualizer => (
                "visualizer",
                Layer::Bottom,
                Anchors::BOTTOM | Anchors::LEFT | Anchors::RIGHT,
                Some((0, 80)),
                Some(0),
                KeyboardInteractivity::None,
                false,
            ),
            WindowRole::ScreenCorner => (
                "corner",
                Layer::Overlay,
                Anchors::ALL,
                Some((0, 12)),
                Some(0),
                KeyboardInteractivity::None,
                false,
            ),
            WindowRole::Notch => (
                "notch",
                Layer::Overlay,
                Anchors::TOP | Anchors::LEFT,
                Some((52, 40)),
                Some(0),
                KeyboardInteractivity::None,
                false,
            ),
            WindowRole::Popup => (
                "popup",
                Layer::Overlay,
                Anchors::NONE,
                Some((0, 0)),
                None,
                KeyboardInteractivity::OnDemand,
                true,
            ),
            WindowRole::Utility => (
                "utility",
                Layer::Top,
                Anchors::NONE,
                Some((320, 200)),
                None,
                KeyboardInteractivity::OnDemand,
                true,
            ),
            WindowRole::Floating => (
                "utility",
                Layer::Overlay,
                Anchors::NONE,
                Some((320, 200)),
                None,
                KeyboardInteractivity::Exclusive,
                true,
            ),
            WindowRole::SessionLock => (
                "session-lock",
                Layer::Overlay,
                Anchors::ALL,
                Some((0, 0)),
                Some(0),
                KeyboardInteractivity::Exclusive,
                true,
            ),
        };
        Self {
            role,
            screen: None,
            xdg: matches!(role, WindowRole::Utility | WindowRole::Floating),
            instance: role.default_instance().to_string(),
            namespace: namespace.to_string(),
            layer,
            anchors,
            size,
            margins: Margins::ZERO,
            exclusive_zone,
            exclusion_mode: ExclusionMode::Normal,
            keyboard_interactivity: keyboard,
            focusable,
            visible: true,
            mask: None,
            click_through: None,
            scale: None,
            keep_mapped_when_hidden: false,
            pause_on_fullscreen: role.pauses_on_fullscreen(),
            hide_in_game_mode: role.hidden_in_game_mode(),
            hide_on_fullscreen: false,
        }
    }

    fn builder(mut self, f: impl FnOnce(&mut Self)) -> Self {
        f(&mut self);
        self
    }

    pub fn with_screen(self, screen: impl Into<String>) -> Self {
        self.builder(|c| c.screen = Some(screen.into()))
    }

    pub fn with_instance(self, instance: impl Into<String>) -> Self {
        self.builder(|c| c.instance = instance.into())
    }

    pub fn with_namespace(self, namespace: impl Into<String>) -> Self {
        self.builder(|c| c.namespace = namespace.into())
    }

    pub fn with_layer(self, layer: Layer) -> Self {
        self.builder(|c| c.layer = layer)
    }

    pub fn with_anchors(self, anchors: Anchors) -> Self {
        self.builder(|c| c.anchors = anchors)
    }

    pub fn with_size(self, width: u32, height: u32) -> Self {
        self.builder(|c| c.size = Some((width, height)))
    }

    pub fn with_margins(self, margins: Margins) -> Self {
        self.builder(|c| c.margins = margins)
    }

    pub fn with_exclusive_zone(self, zone: Option<i32>) -> Self {
        self.builder(|c| c.exclusive_zone = zone)
    }

    pub fn with_exclusion_mode(self, mode: ExclusionMode) -> Self {
        self.builder(|c| c.exclusion_mode = mode)
    }

    pub fn with_keyboard_interactivity(self, mode: KeyboardInteractivity) -> Self {
        self.builder(|c| c.keyboard_interactivity = mode)
    }

    pub fn with_focusable(self, focusable: bool) -> Self {
        self.builder(|c| c.focusable = focusable)
    }

    pub fn with_visible(self, visible: bool) -> Self {
        self.builder(|c| c.visible = visible)
    }

    pub fn with_mask(self, mask: InputRegion) -> Self {
        self.builder(|c| c.mask = Some(mask))
    }

    pub fn with_click_through(self, click_through: bool) -> Self {
        self.builder(|c| c.click_through = Some(click_through))
    }

    pub fn with_scale(self, scale: f32) -> Self {
        self.builder(|c| c.scale = Some(scale))
    }

    pub fn keep_mapped_when_hidden(self, keep: bool) -> Self {
        self.builder(|c| c.keep_mapped_when_hidden = keep)
    }

    pub fn hide_in_game_mode(self, hide: bool) -> Self {
        self.builder(|c| c.hide_in_game_mode = hide)
    }

    pub fn hide_on_fullscreen(self, hide: bool) -> Self {
        self.builder(|c| c.hide_on_fullscreen = hide)
    }

    pub fn key(&self) -> WindowKey {
        WindowKey {
            role: self.role,
            screen: self.screen.clone(),
            instance: self.instance.clone(),
        }
    }

    /// Build a config from an already-resolved `kani_wayland::WindowSpec`.
    pub fn from_wayland_spec(role: WindowRole, spec: &WindowSpec) -> Self {
        let mut cfg = Self::for_role(role);
        cfg.screen = spec.output.clone();
        cfg.xdg = spec.xdg;
        cfg.namespace = spec.namespace.clone();
        cfg.layer = spec.layer;
        cfg.anchors = spec.anchors;
        cfg.size = spec.size;
        cfg.margins = spec.margins;
        cfg.exclusive_zone = spec.exclusive_zone;
        cfg.exclusion_mode = ExclusionMode::Normal;
        cfg.keyboard_interactivity = spec.keyboard_interactivity;
        cfg.scale = Some(spec.scale);
        cfg
    }

    /// Conversion to the platform `WindowSpec`.
    ///
    /// `screen` is used to resolve the scale when no explicit override is
    /// set; `output` always follows the configured screen name.
    pub fn to_wayland_spec(&self, screen: Option<&ScreenInfo>) -> WindowSpec {
        let scale = self
            .scale
            .or_else(|| screen.map(|s| s.scale))
            .unwrap_or(1.0);
        WindowSpec {
            layer: self.layer,
            namespace: self.namespace.clone(),
            anchors: self.anchors,
            size: self.size,
            margins: self.margins,
            exclusive_zone: self.effective_exclusive_zone(),
            keyboard_interactivity: self.keyboard_interactivity,
            output: self.screen.clone(),
            scale,
            xdg: self.xdg,
        }
    }

    /// Exclusive zone after applying [`ExclusionMode`] and normalizing
    /// Kabuto's negative alias to the layer-shell range.
    pub fn effective_exclusive_zone(&self) -> Option<i32> {
        match self.exclusion_mode {
            ExclusionMode::Ignore => Some(0),
            ExclusionMode::Normal => self.exclusive_zone.map(normalize_exclusive_zone),
        }
    }

    /// Whether the compositor may give keyboard focus to this window.
    pub const fn accepts_keyboard_focus(&self) -> bool {
        self.focusable && self.keyboard_interactivity.accepts_keyboard_focus()
    }

    /// Whether the configured anchors accept a positive exclusive zone.
    pub fn reserves_exclusive_zone(&self) -> bool {
        matches!(self.effective_exclusive_zone(), Some(zone) if zone > 0)
            && self.anchors.supports_positive_exclusive_zone()
    }

    /// Input region that will be applied to the surface, considering masks
    /// and KWin-style namespace/role rules.
    pub fn effective_input_region(&self) -> InputRegion {
        resolve_input_region(
            self.role,
            &self.namespace,
            self.layer,
            self.mask.as_ref(),
            self.click_through,
        )
    }

    /// Whether pointer input passes through the surface by default.
    pub fn is_click_through(&self) -> bool {
        self.effective_input_region().is_empty()
    }
}

impl Default for WindowConfig {
    fn default() -> Self {
        Self::for_role(WindowRole::Bar)
    }
}

/// Resolve the input region of a surface following the KWin shell rules:
///
/// - an explicit mask always wins (`Empty` and zero-sized rects are
///   click-through);
/// - wallpaper, visualizer and screen-corner roles are click-through by
///   default (they are decoration/background, never input sinks);
/// - popups always accept pointer input (they belong to a grab/menu chain);
/// - panel (`dock`/`panel`/`utility`/`notch`) surfaces accept input over the
///   full surface unless masked, regardless of their stacking layer (moving a
///   bar to the Overlay layer does not make it click-through).
pub fn resolve_input_region(
    role: WindowRole,
    namespace: &str,
    _layer: Layer,
    mask: Option<&InputRegion>,
    click_through: Option<bool>,
) -> InputRegion {
    if let Some(mask) = mask {
        return match mask {
            InputRegion::Rects(rects) if rects.iter().all(|rect| rect.is_empty()) => {
                InputRegion::Empty
            }
            other => other.clone(),
        };
    }
    if let Some(override_value) = click_through {
        return if override_value {
            InputRegion::Empty
        } else {
            InputRegion::Full
        };
    }
    match role {
        WindowRole::Popup => InputRegion::Full,
        WindowRole::Wallpaper | WindowRole::Visualizer | WindowRole::ScreenCorner => {
            InputRegion::Empty
        }
        WindowRole::Bar
        | WindowRole::Dock
        | WindowRole::Notch
        | WindowRole::Utility
        | WindowRole::Floating
        | WindowRole::SessionLock => {
            let class = NamespaceClass::from_namespace(namespace);
            if class.click_through_by_default() {
                InputRegion::Empty
            } else {
                InputRegion::Full
            }
        }
    }
}

/// Whether a layer is stacked above fullscreen application windows in the
/// KWin-style shell model (`Overlay` maps to KWin's AboveLayer/ActiveLayer
/// behaviour, while `Top`/`Bottom`/`Background` stay below fullscreen).
pub const fn layer_above_fullscreen(layer: Layer) -> bool {
    matches!(layer, Layer::Overlay)
}

/// Whether a namespace is KWin shell chrome (`panel`, `dock`, `utility`,
/// `corner`, `notch`) that must not become a normal window in Overview.
pub fn is_shell_chrome_namespace(namespace: &str) -> bool {
    matches!(
        NamespaceClass::from_namespace(namespace),
        NamespaceClass::Panel
            | NamespaceClass::Dock
            | NamespaceClass::Utility
            | NamespaceClass::Corner
            | NamespaceClass::Notch
    )
}

/// Per-screen `Variants` expansion: picks one preset config from
/// `kani_shell::Variants` using the screen's logical width.
#[derive(Debug, Clone, PartialEq)]
pub struct VariantTemplate {
    pub model: Vec<VariantOption>,
    pub presets: BTreeMap<String, WindowConfig>,
}

impl VariantTemplate {
    pub fn new(model: Vec<VariantOption>) -> Self {
        Self {
            model,
            presets: BTreeMap::new(),
        }
    }

    pub fn with_preset(mut self, name: impl Into<String>, config: WindowConfig) -> Self {
        self.presets.insert(name.into(), config);
        self
    }

    /// Name of the selected variant for a given available width.
    pub fn selected_name(&self, available_width: u32) -> Option<String> {
        let variants = Variants::new(self.model.clone(), available_width);
        variants.current().map(|option| option.name.clone())
    }

    /// Resolve the config for one screen using `base` as identity/fallback.
    pub fn resolve(&self, base: &WindowConfig, screen: &ScreenInfo) -> WindowConfig {
        let selected = self.selected_name(screen.width);
        let mut config = selected
            .as_deref()
            .and_then(|name| self.presets.get(name).cloned())
            .unwrap_or_else(|| base.clone());
        config.role = base.role;
        config.screen = Some(screen.name.clone());
        if config.instance.is_empty() {
            config.instance = base.instance.clone();
        }
        config
    }
}

/// A pure plan: the list of logical windows that should exist in a session.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SessionPlan {
    pub windows: Vec<WindowConfig>,
}

impl SessionPlan {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_windows(windows: Vec<WindowConfig>) -> Self {
        Self { windows }
    }

    pub fn push(&mut self, config: WindowConfig) {
        self.windows.push(config);
    }

    pub fn len(&self) -> usize {
        self.windows.len()
    }

    pub fn is_empty(&self) -> bool {
        self.windows.is_empty()
    }

    pub fn keys(&self) -> Vec<WindowKey> {
        self.windows.iter().map(WindowConfig::key).collect()
    }

    pub fn windows_for_screen(&self, screen: &str) -> Vec<&WindowConfig> {
        self.windows
            .iter()
            .filter(|config| config.screen.as_deref() == Some(screen))
            .collect()
    }

    pub fn into_windows(self) -> Vec<WindowConfig> {
        self.windows
    }
}

/// Expand a [`VariantTemplate`] once per screen.
pub fn expand_variant_plan(
    base: &WindowConfig,
    template: &VariantTemplate,
    screens: &[ScreenInfo],
) -> SessionPlan {
    SessionPlan::from_windows(
        screens
            .iter()
            .map(|screen| template.resolve(base, screen))
            .collect(),
    )
}

/// Convenience: default `Variants` model for a compact/full bar layout.
pub fn compact_full_variants(compact_max_width: u32) -> Vec<VariantOption> {
    vec![
        VariantOption::new("full").width_range(Some(compact_max_width + 1), None),
        VariantOption::new("compact").width_range(None, Some(compact_max_width)),
    ]
}

/// Gravity helper used by popup conversions: preferred growth direction.
pub const fn gravity_grows_up(gravity: Gravity) -> bool {
    matches!(
        gravity,
        Gravity::Top | Gravity::TopLeft | Gravity::TopRight
    )
}

/// Gravity helper used by popup conversions: preferred horizontal growth.
pub const fn gravity_grows_left(gravity: Gravity) -> bool {
    matches!(
        gravity,
        Gravity::Left | Gravity::TopLeft | Gravity::BottomLeft
    )
}
