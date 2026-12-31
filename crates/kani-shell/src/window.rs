//! Pure-Rust models for the Quickshell window API (`PanelWindow`,
//! `FloatingWindow`, `PopupWindow`) and related shell types (`Variants`,
//! `ShellRoot`, `ShellModel`).
//!
//! The models carry no Qt, Wayland or renderer dependency. They expose plain
//! spec structs ([`WindowSpec`], [`PopupSpec`]) that a future platform layer
//! (for example `kani-wayland`) can consume without sharing Rust types.

use std::collections::BTreeMap;

/// Layer-shell stacking layer.
///
/// The numeric values match `zwlr_layer_shell_v1.layer` and
/// `kani_wayland::Layer` (`Background = 0`, `Bottom = 1`, `Top = 2`,
/// `Overlay = 3`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[repr(u32)]
pub enum Layer {
    Background = 0,
    #[default]
    Bottom = 1,
    Top = 2,
    Overlay = 3,
}

impl Layer {
    /// All layers ordered from bottom-most to top-most.
    pub const ALL: [Layer; 4] = [
        Layer::Background,
        Layer::Bottom,
        Layer::Top,
        Layer::Overlay,
    ];

    pub const fn as_u32(self) -> u32 {
        self as u32
    }

    pub const fn from_u32(value: u32) -> Option<Self> {
        match value {
            0 => Some(Layer::Background),
            1 => Some(Layer::Bottom),
            2 => Some(Layer::Top),
            3 => Some(Layer::Overlay),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Layer::Background => "background",
            Layer::Bottom => "bottom",
            Layer::Top => "top",
            Layer::Overlay => "overlay",
        }
    }
}

/// Edge anchors, mirroring `PanelWindow.anchors`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Anchors {
    pub top: bool,
    pub bottom: bool,
    pub left: bool,
    pub right: bool,
}

impl Anchors {
    pub const NONE: Self = Self { top: false, bottom: false, left: false, right: false };

    pub fn all() -> Self {
        Self { top: true, bottom: true, left: true, right: true }
    }

    pub fn horizontal(self) -> bool {
        self.left || self.right
    }

    pub fn vertical(self) -> bool {
        self.top || self.bottom
    }

    pub fn is_empty(self) -> bool {
        !self.top && !self.bottom && !self.left && !self.right
    }

    /// Protocol bitmask matching `zwlr_layer_surface_v1.anchor` and
    /// `kani_wayland::Anchors` (`TOP=1`, `BOTTOM=2`, `LEFT=4`, `RIGHT=8`).
    pub fn to_bits(self) -> u8 {
        (self.top as u8)
            | ((self.bottom as u8) << 1)
            | ((self.left as u8) << 2)
            | ((self.right as u8) << 3)
    }

    pub fn from_bits_truncate(bits: u8) -> Self {
        Self {
            top: bits & 1 != 0,
            bottom: bits & 2 != 0,
            left: bits & 4 != 0,
            right: bits & 8 != 0,
        }
    }
}

/// Edge margins in logical pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Margins {
    pub top: i32,
    pub bottom: i32,
    pub left: i32,
    pub right: i32,
}

impl Margins {
    pub const ZERO: Self = Self { top: 0, bottom: 0, left: 0, right: 0 };

    pub fn uniform(value: i32) -> Self {
        Self { top: value, bottom: value, left: value, right: value }
    }

    pub fn is_zero(self) -> bool {
        self.top == 0 && self.bottom == 0 && self.left == 0 && self.right == 0
    }

    /// Margins that take effect for an anchor set (un-anchored edges are
    /// zeroed by the compositor, matching the layer-shell protocol).
    pub fn effective_for(self, anchors: Anchors) -> Self {
        Self {
            top: if anchors.top { self.top } else { 0 },
            bottom: if anchors.bottom { self.bottom } else { 0 },
            left: if anchors.left { self.left } else { 0 },
            right: if anchors.right { self.right } else { 0 },
        }
    }
}

/// Keyboard interactivity requested from the compositor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum KeyboardInteractivity {
    #[default]
    None,
    Exclusive,
    OnDemand,
}

impl KeyboardInteractivity {
    /// Wire value expected by `zwlr_layer_surface_v1`.
    pub const fn as_u32(self) -> u32 {
        match self {
            KeyboardInteractivity::None => 0,
            KeyboardInteractivity::Exclusive => 1,
            KeyboardInteractivity::OnDemand => 2,
        }
    }

    pub const fn from_u32(value: u32) -> Option<Self> {
        match value {
            0 => Some(KeyboardInteractivity::None),
            1 => Some(KeyboardInteractivity::Exclusive),
            2 => Some(KeyboardInteractivity::OnDemand),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            KeyboardInteractivity::None => "none",
            KeyboardInteractivity::Exclusive => "exclusive",
            KeyboardInteractivity::OnDemand => "on-demand",
        }
    }
}

/// How a panel asks the compositor to reserve screen space.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum ExclusionMode {
    #[default]
    Normal,
    Ignore,
}

/// Plain-platform window description consumed by the Wayland layer.
///
/// Field names and meaning intentionally match the layer-shell concept graph
/// documented in `docs/ARCHITECTURE.md` without depending on
/// the `kani-wayland` crate so both crates stay decoupled.
#[derive(Debug, Clone, PartialEq)]
pub struct WindowSpec {
    pub layer: Layer,
    pub namespace: String,
    pub anchors: Anchors,
    pub size: Option<(u32, u32)>,
    pub margins: Margins,
    pub exclusive_zone: Option<i32>,
    pub keyboard_interactivity: KeyboardInteractivity,
    pub output: Option<String>,
    pub scale: f32,
    pub background: String,
    pub focusable: bool,
    pub visible: bool,
    /// Optional input mask (empty region = click-through).
    pub mask: Option<Region>,
    /// True for xdg-shell utility windows (`FloatingWindow`); false for
    /// layer-shell panels. Kept explicit because layer-shell namespaces such
    /// as `"utility"` are still layer surfaces.
    pub xdg_role: bool,
}

impl Default for WindowSpec {
    fn default() -> Self {
        Self {
            layer: Layer::Bottom,
            namespace: String::new(),
            anchors: Anchors::default(),
            size: None,
            margins: Margins::default(),
            exclusive_zone: None,
            keyboard_interactivity: KeyboardInteractivity::None,
            output: None,
            scale: 1.0,
            background: String::from("transparent"),
            focusable: false,
            visible: true,
            mask: None,
            xdg_role: false,
        }
    }
}

/// `PanelWindow`: an anchored layer-shell surface (bars, docks, wallpapers).
#[derive(Debug, Clone, PartialEq)]
pub struct PanelWindow {
    pub screen: Option<String>,
    pub anchors: Anchors,
    pub margins: Margins,
    pub exclusive_zone: Option<i32>,
    pub exclusion_mode: ExclusionMode,
    pub layer: Layer,
    pub namespace: String,
    pub keyboard_interactivity: KeyboardInteractivity,
    pub color: String,
    pub focusable: bool,
    pub visible: bool,
    pub implicit_width: Option<u32>,
    pub implicit_height: Option<u32>,
    pub scale: f32,
    pub mask: Option<Region>,
}

impl Default for PanelWindow {
    fn default() -> Self {
        Self {
            screen: None,
            anchors: Anchors::default(),
            margins: Margins::default(),
            exclusive_zone: None,
            exclusion_mode: ExclusionMode::Normal,
            layer: Layer::Top,
            namespace: String::from("panel"),
            keyboard_interactivity: KeyboardInteractivity::None,
            color: String::from("transparent"),
            focusable: false,
            visible: true,
            implicit_width: None,
            implicit_height: None,
            scale: 1.0,
            mask: None,
        }
    }
}

impl PanelWindow {
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets canvas size explicitly (both widths are optional in QML).
    pub fn with_size(mut self, width: u32, height: u32) -> Self {
        self.implicit_width = Some(width);
        self.implicit_height = Some(height);
        self
    }

    /// Effective size for the platform layer: explicit dimensions, with zero
    /// meaning "determined by anchors/exclusive zone".
    pub fn effective_size(&self) -> (u32, u32) {
        (self.implicit_width.unwrap_or(0), self.implicit_height.unwrap_or(0))
    }

    /// Converts this panel model to the plain spec consumed by the platform.
    pub fn to_spec(&self) -> WindowSpec {
        let size = match (self.implicit_width, self.implicit_height) {
            (None, None) => None,
            (w, h) => Some((w.unwrap_or(0), h.unwrap_or(0))),
        };
        WindowSpec {
            layer: self.layer,
            namespace: self.namespace.clone(),
            anchors: self.anchors,
            size,
            margins: self.margins,
            exclusive_zone: match self.exclusion_mode {
                ExclusionMode::Ignore => Some(0),
                ExclusionMode::Normal => self.exclusive_zone,
            },
            keyboard_interactivity: self.keyboard_interactivity,
            output: self.screen.clone(),
            scale: self.scale,
            background: self.color.clone(),
            focusable: self.focusable,
            visible: self.visible,
            mask: self.mask.clone(),
            xdg_role: false,
        }
    }

    /// Protocol wire values for the layer-shell properties carried by the
    /// panel model (`layer`, `anchors`, `keyboard_interactivity`).
    pub fn wire_properties(&self) -> (u32, u32, u32) {
        (
            self.layer.as_u32(),
            self.anchors.to_bits() as u32,
            self.keyboard_interactivity.as_u32(),
        )
    }
}

/// Inclusive/exclusive rectangles used as an input mask.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Region {
    pub rects: Vec<(i32, i32, i32, i32)>,
}

impl Region {
    /// Empty region (no point accepts input; click-through mask).
    pub fn empty() -> Self {
        Self { rects: Vec::new() }
    }

    /// Build a region from `(x, y, width, height)` rects, dropping
    /// non-positive ones.
    pub fn from_rects(rects: impl IntoIterator<Item = (i32, i32, i32, i32)>) -> Self {
        Self {
            rects: rects
                .into_iter()
                .filter(|&(_, _, w, h)| w > 0 && h > 0)
                .collect(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.rects.iter().all(|&(_, _, w, h)| w <= 0 || h <= 0)
    }

    pub fn contains(&self, x: i32, y: i32) -> bool {
        self.rects.iter().any(|&(rx, ry, rw, rh)| x >= rx && y >= ry && x < rx + rw && y < ry + rh)
    }
}

/// `FloatingWindow`: a free-standing xdg surface with a fixed position/size.
#[derive(Debug, Clone, PartialEq)]
pub struct FloatingWindow {
    pub title: String,
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub visible: bool,
    pub color: String,
    pub focusable: bool,
    pub scale: f32,
    pub namespace: String,
}

impl Default for FloatingWindow {
    fn default() -> Self {
        Self {
            title: String::new(),
            x: 0,
            y: 0,
            width: 0,
            height: 0,
            visible: false,
            color: String::from("transparent"),
            focusable: true,
            scale: 1.0,
            namespace: String::from("floating"),
        }
    }
}

impl FloatingWindow {
    pub fn new() -> Self {
        Self::default()
    }

    /// Converts to a plain spec. Floating windows are placed on the overlay
    /// layer with no anchors; position is carried by margins (left/top).
    pub fn to_spec(&self) -> WindowSpec {
        WindowSpec {
            layer: Layer::Overlay,
            namespace: self.namespace.clone(),
            anchors: Anchors::default(),
            size: Some((self.width, self.height)),
            margins: Margins { top: self.y, bottom: 0, left: self.x, right: 0 },
            exclusive_zone: None,
            keyboard_interactivity: if self.focusable {
                KeyboardInteractivity::Exclusive
            } else {
                KeyboardInteractivity::None
            },
            output: None,
            scale: self.scale,
            background: self.color.clone(),
            focusable: self.focusable,
            visible: self.visible,
            mask: None,
            xdg_role: true,
        }
    }
}

/// Popup gravity, mirroring the xdg_popup anchor/position concept.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Gravity {
    #[default]
    None,
    Top,
    Bottom,
    Left,
    Right,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

/// Plain popup description consumed by the platform layer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PopupSpec {
    pub anchor_x: i32,
    pub anchor_y: i32,
    pub anchor_width: u32,
    pub anchor_height: u32,
    pub anchor_gravity: Gravity,
    pub popup_gravity: Gravity,
    pub offset_x: i32,
    pub offset_y: i32,
    pub width: u32,
    pub height: u32,
    pub focusable: bool,
    pub visible: bool,
    /// Request an xdg_popup grab (menus and modal popovers).
    pub grab: bool,
}

impl Default for PopupSpec {
    fn default() -> Self {
        Self {
            anchor_x: 0,
            anchor_y: 0,
            anchor_width: 0,
            anchor_height: 0,
            anchor_gravity: Gravity::None,
            popup_gravity: Gravity::None,
            offset_x: 0,
            offset_y: 0,
            width: 0,
            height: 0,
            focusable: true,
            visible: false,
            grab: false,
        }
    }
}

/// `PopupWindow`: a transient xdg_popup anchored to a rectangle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PopupWindow {
    pub spec: PopupSpec,
    pub color: String,
    pub namespace: String,
}

impl Default for PopupWindow {
    fn default() -> Self {
        Self {
            spec: PopupSpec::default(),
            color: String::from("transparent"),
            namespace: String::from("popup"),
        }
    }
}

impl PopupWindow {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn open(&mut self) {
        self.spec.visible = true;
    }

    pub fn close(&mut self) {
        self.spec.visible = false;
    }

    pub fn is_open(&self) -> bool {
        self.spec.visible
    }

    /// Anchors the popup to a rect in logical coordinates.
    pub fn anchor_to(&mut self, x: i32, y: i32, width: u32, height: u32) {
        self.spec.anchor_x = x;
        self.spec.anchor_y = y;
        self.spec.anchor_width = width;
        self.spec.anchor_height = height;
    }

    pub fn set_grab(&mut self, grab: bool) {
        self.spec.grab = grab;
    }

    pub fn set_size(&mut self, width: u32, height: u32) {
        self.spec.width = width;
        self.spec.height = height;
    }

    pub fn to_spec(&self) -> PopupSpec {
        self.spec.clone()
    }
}

/// One option in a [`Variants`] model.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VariantOption {
    pub name: String,
    /// Minimum container width at which this variant is eligible.
    pub min_width: Option<u32>,
    /// Maximum container width at which this variant is eligible.
    pub max_width: Option<u32>,
    pub available: bool,
}

impl VariantOption {
    pub fn new(name: impl Into<String>) -> Self {
        Self { name: name.into(), min_width: None, max_width: None, available: true }
    }

    pub fn width_range(mut self, min: Option<u32>, max: Option<u32>) -> Self {
        self.min_width = min;
        self.max_width = max;
        self
    }

    pub fn available(mut self, available: bool) -> Self {
        self.available = available;
        self
    }

    pub fn matches_width(&self, width: u32) -> bool {
        self.min_width.is_none_or(|min| width >= min)
            && self.max_width.is_none_or(|max| width <= max)
    }
}

/// `Variants`: chooses one variant from `model` based on available width and
/// per-variant availability. Selection prefers the last matching available
/// option (most specific after narrower ranges) and falls back to the first
/// available option, then to index 0.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Variants {
    pub model: Vec<VariantOption>,
    pub delegate: Option<String>,
    pub available_width: u32,
}

impl Variants {
    pub fn new(model: Vec<VariantOption>, available_width: u32) -> Self {
        Self { model, delegate: None, available_width }
    }

    /// Index of the active variant, or `None` when the model is empty.
    pub fn selected_index(&self) -> Option<usize> {
        if self.model.is_empty() {
            return None;
        }
        let matching = self
            .model
            .iter()
            .enumerate()
            .rev()
            .find(|(_, option)| option.available && option.matches_width(self.available_width))
            .map(|(index, _)| index);
        if matching.is_some() {
            return matching;
        }
        self.model
            .iter()
            .position(|option| option.available)
            .or(Some(0))
    }

    pub fn current(&self) -> Option<&VariantOption> {
        self.selected_index().and_then(|index| self.model.get(index))
    }

    /// Updates the width and returns whether the selected variant changed.
    pub fn set_available_width(&mut self, width: u32) -> bool {
        let before = self.selected_index();
        self.available_width = width;
        before != self.selected_index()
    }

    /// Updates one option's availability and returns whether the selection changed.
    pub fn set_available(&mut self, index: usize, available: bool) -> bool {
        let before = self.selected_index();
        if let Some(option) = self.model.get_mut(index) {
            option.available = available;
        }
        before != self.selected_index()
    }
}

/// Minimal `ShellRoot`: a named root entry point with its windows.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ShellRoot {
    pub name: String,
    pub source: Option<String>,
    pub panels: Vec<PanelWindow>,
    pub floating: Vec<FloatingWindow>,
    pub popups: Vec<PopupWindow>,
}

impl ShellRoot {
    pub fn new(name: impl Into<String>) -> Self {
        Self { name: name.into(), ..Self::default() }
    }
}

/// Minimal `ShellModel`: ordered collection of roots keyed by name.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ShellModel {
    pub roots: BTreeMap<String, ShellRoot>,
    pub active: Option<String>,
}

impl ShellModel {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_root(&mut self, root: ShellRoot) -> bool {
        if self.roots.contains_key(&root.name) {
            return false;
        }
        if self.active.is_none() {
            self.active = Some(root.name.clone());
        }
        self.roots.insert(root.name.clone(), root);
        true
    }

    pub fn remove_root(&mut self, name: &str) -> Option<ShellRoot> {
        let removed = self.roots.remove(name);
        if self.active.as_deref() == Some(name) {
            self.active = self.roots.keys().next().cloned();
        }
        removed
    }

    pub fn active_root(&self) -> Option<&ShellRoot> {
        self.active.as_deref().and_then(|name| self.roots.get(name))
    }

    pub fn set_active(&mut self, name: &str) -> bool {
        if self.roots.contains_key(name) {
            self.active = Some(name.to_string());
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panel_spec_maps_anchors_margins_and_size() {
        let mut panel = PanelWindow::new();
        panel.anchors = Anchors { top: true, bottom: false, left: true, right: true };
        panel.margins = Margins { top: 4, bottom: 0, left: 8, right: 8 };
        panel.implicit_height = Some(32);
        panel.exclusive_zone = Some(32);
        panel.screen = Some("DP-1".into());
        panel.layer = Layer::Top;
        let spec = panel.to_spec();
        assert_eq!(spec.anchors, panel.anchors);
        assert_eq!(spec.margins, panel.margins);
        assert_eq!(spec.size, Some((0, 32)));
        assert_eq!(spec.exclusive_zone, Some(32));
        assert_eq!(spec.output.as_deref(), Some("DP-1"));
        assert_eq!(spec.layer, Layer::Top);
        assert!(spec.anchors.horizontal());
    }

    #[test]
    fn exclusion_ignore_zeroes_exclusive_zone() {
        let mut panel = PanelWindow::new();
        panel.exclusive_zone = Some(40);
        panel.exclusion_mode = ExclusionMode::Ignore;
        assert_eq!(panel.to_spec().exclusive_zone, Some(0));
    }

    #[test]
    fn floating_and_popup_specs_are_plain_data() {
        let mut floating = FloatingWindow::new();
        floating.x = 100;
        floating.y = 50;
        floating.width = 320;
        floating.height = 200;
        floating.visible = true;
        let spec = floating.to_spec();
        assert_eq!(spec.size, Some((320, 200)));
        assert_eq!((spec.margins.left, spec.margins.top), (100, 50));
        assert!(spec.focusable);

        let mut popup = PopupWindow::new();
        assert!(!popup.is_open());
        popup.anchor_to(10, 20, 30, 40);
        popup.open();
        let pspec = popup.to_spec();
        assert!(pspec.visible);
        assert_eq!((pspec.anchor_x, pspec.anchor_y), (10, 20));
        popup.close();
        assert!(!popup.is_open());
    }

    #[test]
    fn variants_select_by_width_and_availability() {
        let model = vec![
            VariantOption::new("full").width_range(Some(600), None),
            VariantOption::new("compact").width_range(None, Some(599)),
        ];
        let mut variants = Variants::new(model, 800);
        assert_eq!(variants.current().unwrap().name, "full");
        assert!(variants.set_available_width(400));
        assert_eq!(variants.current().unwrap().name, "compact");
        // Disabling the matching option falls back to another available one.
        assert!(variants.set_available(1, false));
        assert_eq!(variants.current().unwrap().name, "full");
        // With nothing available the fallback stays index 0.
        assert!(!variants.set_available(0, false));
        assert_eq!(variants.selected_index(), Some(0));
    }

    #[test]
    fn variants_empty_model_has_no_selection() {
        let variants = Variants::default();
        assert_eq!(variants.selected_index(), None);
        assert!(variants.current().is_none());
    }

    #[test]
    fn shell_model_tracks_active_root() {
        let mut model = ShellModel::new();
        assert!(model.add_root(ShellRoot::new("main")));
        assert!(!model.add_root(ShellRoot::new("main")));
        assert_eq!(model.active.as_deref(), Some("main"));
        assert!(model.add_root(ShellRoot::new("other")));
        assert!(model.set_active("other"));
        assert!(!model.set_active("missing"));
        model.remove_root("other");
        assert_eq!(model.active.as_deref(), Some("main"));
    }

    #[test]
    fn layer_anchor_keyboard_wire_helpers_match_protocol() {
        assert_eq!(Layer::Background.as_u32(), 0);
        assert_eq!(Layer::Bottom.as_u32(), 1);
        assert_eq!(Layer::Top.as_u32(), 2);
        assert_eq!(Layer::Overlay.as_u32(), 3);
        for layer in Layer::ALL {
            assert_eq!(Layer::from_u32(layer.as_u32()), Some(layer));
        }
        assert_eq!(Layer::from_u32(4), None);

        let anchors = Anchors { top: true, bottom: false, left: true, right: false };
        assert_eq!(anchors.to_bits(), 1 | 4);
        assert_eq!(Anchors::from_bits_truncate(0x0f), Anchors::all());
        assert_eq!(Anchors::from_bits_truncate(0xff), Anchors::all());
        assert!(Anchors::NONE.is_empty());

        let margins = Margins { top: 1, bottom: 2, left: 3, right: 4 };
        assert_eq!(
            margins.effective_for(Anchors { top: true, bottom: false, left: false, right: true }),
            Margins { top: 1, bottom: 0, left: 0, right: 4 }
        );
        assert!(Margins::ZERO.is_zero());

        assert_eq!(KeyboardInteractivity::None.as_u32(), 0);
        assert_eq!(KeyboardInteractivity::Exclusive.as_u32(), 1);
        assert_eq!(KeyboardInteractivity::OnDemand.as_u32(), 2);
        for mode in [
            KeyboardInteractivity::None,
            KeyboardInteractivity::Exclusive,
            KeyboardInteractivity::OnDemand,
        ] {
            assert_eq!(KeyboardInteractivity::from_u32(mode.as_u32()), Some(mode));
        }
        assert_eq!(KeyboardInteractivity::from_u32(3), None);

        let mut panel = PanelWindow::new();
        panel.layer = Layer::Overlay;
        panel.anchors = Anchors { top: true, bottom: false, left: true, right: true };
        panel.keyboard_interactivity = KeyboardInteractivity::OnDemand;
        assert_eq!(panel.wire_properties(), (3, 1 | 4 | 8, 2));
    }

    #[test]
    fn panel_mask_and_popup_grab_flow_into_specs() {
        let mut panel = PanelWindow::new().with_size(1920, 32);
        panel.mask = Some(Region::from_rects([(10, 0, 100, 32), (0, 0, 0, 5)]));
        let spec = panel.to_spec();
        assert_eq!(
            spec.mask,
            Some(Region { rects: vec![(10, 0, 100, 32)] })
        );

        assert_eq!(Region::empty(), Region { rects: vec![] });
        assert!(Region::empty().is_empty());
        assert!(!spec.mask.as_ref().unwrap().is_empty());

        let mut popup = PopupWindow::new();
        popup.anchor_to(1, 2, 3, 4);
        popup.set_size(200, 120);
        popup.set_grab(true);
        let pspec = popup.to_spec();
        assert_eq!((pspec.width, pspec.height), (200, 120));
        assert!(pspec.grab);
        assert!(pspec.visible == false);
        popup.open();
        assert!(popup.to_spec().visible);
    }

    #[test]
    fn region_mask_contains_points() {
        let region = Region { rects: vec![(0, 0, 100, 20)] };
        assert!(region.contains(50, 10));
        assert!(!region.contains(100, 10));
        assert!(!region.contains(50, 20));
    }
}
