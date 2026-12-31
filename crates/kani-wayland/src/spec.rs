//! Public window configuration types shared with Kani's QML layer.
//!
//! These types mirror the subset of Quickshell's `PanelWindow`/`Window`
//! configuration that maps onto `zwlr_layer_shell_v1`, `xdg-shell` and the
//! Wayland core protocol.  Everything in this module is pure data and can be
//! tested without a compositor.

use std::fmt;

/// Stacking layer for a layer-shell surface (`zwlr_layer_shell_v1.layer`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[repr(u32)]
pub enum Layer {
    Background = 0,
    Bottom = 1,
    #[default]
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

    /// Wire value expected by `zwlr_layer_shell_v1`.
    pub const fn as_u32(self) -> u32 {
        self as u32
    }

    /// Parse a wire value, returning `None` for invalid values.
    pub const fn from_u32(value: u32) -> Option<Layer> {
        match value {
            0 => Some(Layer::Background),
            1 => Some(Layer::Bottom),
            2 => Some(Layer::Top),
            3 => Some(Layer::Overlay),
            _ => None,
        }
    }

    /// Human-readable protocol name.
    pub const fn name(self) -> &'static str {
        match self {
            Layer::Background => "background",
            Layer::Bottom => "bottom",
            Layer::Top => "top",
            Layer::Overlay => "overlay",
        }
    }
}

/// Edge anchors of a layer surface.
///
/// The bit values match `zwlr_layer_surface_v1.anchor`.  A small hand-written
/// bitflags type keeps the public API stable and avoids leaking a dependency
/// on a particular `bitflags` major version.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Anchors(u8);

impl Anchors {
    pub const NONE: Anchors = Anchors(0);
    pub const TOP: Anchors = Anchors(1);
    pub const BOTTOM: Anchors = Anchors(2);
    pub const LEFT: Anchors = Anchors(4);
    pub const RIGHT: Anchors = Anchors(8);
    pub const ALL: Anchors = Anchors(1 | 2 | 4 | 8);

    /// Empty anchor set.
    pub const fn empty() -> Self {
        Anchors::NONE
    }

    /// Build an anchor set from raw protocol bits.
    pub const fn from_bits(bits: u8) -> Option<Self> {
        if bits & !0x0f == 0 {
            Some(Anchors(bits))
        } else {
            None
        }
    }

    /// Build an anchor set from raw protocol bits, masking unknown bits.
    pub const fn from_bits_truncate(bits: u8) -> Self {
        Anchors(bits & 0x0f)
    }

    /// Raw protocol bitmask.
    pub const fn bits(self) -> u8 {
        self.0
    }

    /// Raw protocol bitmask as `u32` (the type used by libwayland requests).
    pub const fn bits_u32(self) -> u32 {
        self.0 as u32
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub const fn contains(self, other: Anchors) -> bool {
        self.0 & other.0 == other.0
    }

    pub const fn intersects(self, other: Anchors) -> bool {
        self.0 & other.0 != 0
    }

    pub fn insert(&mut self, other: Anchors) {
        self.0 |= other.0;
    }

    pub fn remove(&mut self, other: Anchors) {
        self.0 &= !other.0;
    }

    pub fn toggle(&mut self, other: Anchors) {
        self.0 ^= other.0;
    }

    pub const fn union(self, other: Anchors) -> Anchors {
        Anchors(self.0 | other.0)
    }

    pub const fn intersection(self, other: Anchors) -> Anchors {
        Anchors(self.0 & other.0)
    }

    /// True when both horizontal edges are anchored.
    pub const fn spans_horizontal(self) -> bool {
        self.contains(Anchors::LEFT) && self.contains(Anchors::RIGHT)
    }

    /// True when both vertical edges are anchored.
    pub const fn spans_vertical(self) -> bool {
        self.contains(Anchors::TOP) && self.contains(Anchors::BOTTOM)
    }

    /// True when the surface is anchored to exactly one horizontal edge.
    pub const fn single_horizontal(self) -> bool {
        self.contains(Anchors::LEFT) ^ self.contains(Anchors::RIGHT)
    }

    /// True when the surface is anchored to exactly one vertical edge.
    pub const fn single_vertical(self) -> bool {
        self.contains(Anchors::TOP) ^ self.contains(Anchors::BOTTOM)
    }

    /// Whether a positive exclusive zone is meaningful for these anchors.
    ///
    /// The protocol ignores a positive exclusive zone unless the surface is
    /// anchored to a single edge (optionally with both perpendicular edges).
    /// Corners, opposite parallel edges and unanchored surfaces collapse to
    /// zero.
    pub const fn supports_positive_exclusive_zone(self) -> bool {
        let horizontal = self.single_vertical()
            && (self.spans_horizontal()
                || (!self.contains(Anchors::LEFT) && !self.contains(Anchors::RIGHT)));
        let vertical = self.single_horizontal()
            && (self.spans_vertical()
                || (!self.contains(Anchors::TOP) && !self.contains(Anchors::BOTTOM)));
        horizontal || vertical
    }
}

impl std::ops::BitOr for Anchors {
    type Output = Anchors;
    fn bitor(self, rhs: Anchors) -> Anchors {
        self.union(rhs)
    }
}

impl std::ops::BitOrAssign for Anchors {
    fn bitor_assign(&mut self, rhs: Anchors) {
        self.insert(rhs);
    }
}

impl std::ops::BitAnd for Anchors {
    type Output = Anchors;
    fn bitand(self, rhs: Anchors) -> Anchors {
        self.intersection(rhs)
    }
}

impl std::ops::BitAndAssign for Anchors {
    fn bitand_assign(&mut self, rhs: Anchors) {
        self.0 &= rhs.0;
    }
}

impl std::ops::BitXor for Anchors {
    type Output = Anchors;
    fn bitxor(self, rhs: Anchors) -> Anchors {
        Anchors(self.0 ^ rhs.0)
    }
}

impl std::ops::Not for Anchors {
    type Output = Anchors;
    fn not(self) -> Anchors {
        Anchors(!self.0 & 0x0f)
    }
}

/// Margins from the anchored edges, in surface-local (logical) pixels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub struct Margins {
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub left: i32,
}

impl Margins {
    pub const ZERO: Margins = Margins {
        top: 0,
        right: 0,
        bottom: 0,
        left: 0,
    };

    pub const fn new(top: i32, right: i32, bottom: i32, left: i32) -> Self {
        Self {
            top,
            right,
            bottom,
            left,
        }
    }

    pub const fn all(value: i32) -> Self {
        Self {
            top: value,
            right: value,
            bottom: value,
            left: value,
        }
    }

    pub const fn is_zero(self) -> bool {
        self.top == 0 && self.right == 0 && self.bottom == 0 && self.left == 0
    }

    /// Margins that actually take effect for a given anchor set.
    ///
    /// The compositor ignores margins on edges that are not anchored, so the
    /// pure layout model mirrors that by zeroing them.
    pub const fn effective_for(self, anchors: Anchors) -> Margins {
        Margins {
            top: if anchors.contains(Anchors::TOP) {
                self.top
            } else {
                0
            },
            right: if anchors.contains(Anchors::RIGHT) {
                self.right
            } else {
                0
            },
            bottom: if anchors.contains(Anchors::BOTTOM) {
                self.bottom
            } else {
                0
            },
            left: if anchors.contains(Anchors::LEFT) {
                self.left
            } else {
                0
            },
        }
    }

    pub const fn horizontal(self) -> i32 {
        self.left + self.right
    }

    pub const fn vertical(self) -> i32 {
        self.top + self.bottom
    }
}

/// Keyboard focus policy of a layer surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[repr(u32)]
pub enum KeyboardInteractivity {
    #[default]
    None = 0,
    Exclusive = 1,
    OnDemand = 2,
}

impl KeyboardInteractivity {
    /// Wire value expected by `zwlr_layer_surface_v1.set_keyboard_interactivity`.
    pub const fn as_u32(self) -> u32 {
        self as u32
    }

    pub const fn from_u32(value: u32) -> Option<Self> {
        match value {
            0 => Some(Self::None),
            1 => Some(Self::Exclusive),
            2 => Some(Self::OnDemand),
            _ => None,
        }
    }

    /// Whether the compositor may deliver keyboard focus to the surface.
    pub const fn accepts_keyboard_focus(self) -> bool {
        !matches!(self, Self::None)
    }
}

/// High-level surface role derived from the layer-shell namespace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SurfaceKind {
    /// `zwlr_layer_surface_v1` surface.
    Layer,
    /// `xdg_toplevel` utility/floating window.
    Utility,
    /// `xdg_popup` attached to a parent surface.
    Popup,
}

/// KWin-style classification of the layer-shell namespace.
///
/// KWin and wlroots compositors attach behaviour to well-known namespaces
/// (`panel`, `dock`, `wallpaper`, ...).  The classification is advisory for
/// the spec defaults (layer, anchors, keyboard interactivity, exclusive zone
/// policy and default input region), while the explicit [`WindowSpec`] fields
/// always win once set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NamespaceClass {
    Panel,
    Dock,
    Wallpaper,
    Visualizer,
    Corner,
    Notch,
    Notification,
    Utility,
    Popup,
    Generic,
}

/// Policy for the default exclusive zone of a namespace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ExclusiveZonePolicy {
    /// Panels/docks reserve space (`exclusive_zone > 0`).
    Positive,
    /// Wallpapers stretch below panels (`exclusive_zone = -1`).
    Stretch,
    /// Notifications avoid panels but do not reserve space (`0`).
    Avoid,
    /// Role does not use the layer-shell exclusive zone (xdg roles).
    NotApplicable,
}

impl NamespaceClass {
    /// Classify a layer-shell namespace, case-insensitively.
    pub fn from_namespace(namespace: &str) -> Self {
        let lowered = namespace.trim().to_ascii_lowercase();
        match lowered.as_str() {
            "panel" | "bar" | "statusbar" | "topbar" | "bottombar" => Self::Panel,
            "dock" | "taskbar" | "launcher" => Self::Dock,
            "wallpaper" | "background" | "desktop-background" => Self::Wallpaper,
            "visualizer" | "visualiser" => Self::Visualizer,
            "corner" | "corners" | "screen-corner" | "screen-corner-strip" => Self::Corner,
            "notch" | "screen-notch" => Self::Notch,
            "notification" | "notifications" | "osd" | "toast" => Self::Notification,
            "utility" | "dialog" | "floating" => Self::Utility,
            "popup" | "menu" | "contextmenu" | "context-menu" | "tooltip" | "dropdown" => {
                Self::Popup
            }
            _ => Self::Generic,
        }
    }

    /// Protocol role family used for this namespace.
    pub const fn kind(self) -> SurfaceKind {
        match self {
            Self::Utility => SurfaceKind::Utility,
            Self::Popup => SurfaceKind::Popup,
            _ => SurfaceKind::Layer,
        }
    }

    /// Recommended layer when the caller does not override it.
    pub const fn default_layer(self) -> Layer {
        match self {
            Self::Wallpaper => Layer::Background,
            Self::Visualizer => Layer::Bottom,
            Self::Corner | Self::Notch | Self::Notification | Self::Popup => Layer::Overlay,
            _ => Layer::Top,
        }
    }

    /// Recommended anchors for the namespace.
    pub const fn default_anchors(self) -> Anchors {
        match self {
            Self::Panel => Anchors(Anchors::TOP.0 | Anchors::LEFT.0 | Anchors::RIGHT.0),
            Self::Dock => Anchors(Anchors::BOTTOM.0 | Anchors::LEFT.0 | Anchors::RIGHT.0),
            Self::Wallpaper | Self::Corner => Anchors::ALL,
            Self::Visualizer => {
                Anchors(Anchors::BOTTOM.0 | Anchors::LEFT.0 | Anchors::RIGHT.0)
            }
            Self::Notch | Self::Generic => Anchors::TOP,
            Self::Notification | Self::Utility | Self::Popup => Anchors::NONE,
        }
    }

    /// Recommended keyboard interactivity for the namespace.
    pub const fn default_keyboard_interactivity(self) -> KeyboardInteractivity {
        match self {
            Self::Utility | Self::Popup => KeyboardInteractivity::OnDemand,
            Self::Panel => KeyboardInteractivity::OnDemand,
            Self::Dock
            | Self::Wallpaper
            | Self::Visualizer
            | Self::Corner
            | Self::Notch
            | Self::Notification
            | Self::Generic => KeyboardInteractivity::None,
        }
    }

    /// Recommended exclusive-zone handling for the namespace.
    pub const fn exclusive_zone_policy(self) -> ExclusiveZonePolicy {
        match self {
            Self::Panel | Self::Dock => ExclusiveZonePolicy::Positive,
            Self::Wallpaper | Self::Visualizer => ExclusiveZonePolicy::Stretch,
            Self::Corner | Self::Notch | Self::Notification => ExclusiveZonePolicy::Avoid,
            Self::Utility | Self::Popup => ExclusiveZonePolicy::NotApplicable,
            Self::Generic => ExclusiveZonePolicy::Positive,
        }
    }

    /// Suggested exclusive-zone value for compositors that follow KWin rules.
    pub const fn default_exclusive_zone(self) -> Option<i32> {
        match self.exclusive_zone_policy() {
            ExclusiveZonePolicy::Positive => Some(0),
            ExclusiveZonePolicy::Stretch => Some(-1),
            ExclusiveZonePolicy::Avoid => Some(0),
            ExclusiveZonePolicy::NotApplicable => None,
        }
    }

    /// Whether the namespace is click-through by default (empty input region).
    pub const fn click_through_by_default(self) -> bool {
        matches!(self, Self::Wallpaper | Self::Visualizer | Self::Corner)
    }

    /// Whether pointer/touch events normally reach the surface.
    pub const fn accepts_pointer(self) -> bool {
        !self.click_through_by_default()
    }

    /// Whether the surface is expected to be a layer-shell surface.
    pub const fn is_layer_shell(self) -> bool {
        !matches!(self.kind(), SurfaceKind::Utility | SurfaceKind::Popup)
    }

    /// Namespace used for the xdg utility/popup fallback role.
    pub const fn protocol_namespace(self) -> &'static str {
        match self {
            Self::Utility => "utility",
            Self::Popup => "popup",
            _ => "layer",
        }
    }
}

/// Window configuration compatible with Kani/Quickshell `PanelWindow`.
#[derive(Debug, Clone, PartialEq)]
pub struct WindowSpec {
    /// Stacking layer.
    pub layer: Layer,
    /// Layer-shell namespace (`panel`, `dock`, `wallpaper`, ...).
    pub namespace: String,
    /// Anchored edges.
    pub anchors: Anchors,
    /// Requested surface-local size. `None` lets the compositor decide both
    /// axes; zero in an axis lets the compositor decide that axis.
    pub size: Option<(u32, u32)>,
    /// Margins from anchored edges.
    pub margins: Margins,
    /// Exclusive zone in surface-local pixels. `None` means 0, `Some(-1)`
    /// means the surface stretches over reserved space.
    pub exclusive_zone: Option<i32>,
    /// Keyboard focus policy.
    pub keyboard_interactivity: KeyboardInteractivity,
    /// Optional output connector name (`DP-1`, `HDMI-A-1`, ...).
    pub output: Option<String>,
    /// Base scale factor (DPR). Compositor output/fractional scales can raise
    /// the effective scale.
    pub scale: f32,
    /// Explicit xdg-shell utility role. Layer-shell namespaces such as
    /// `"utility"` remain layer surfaces when this is false.
    pub xdg: bool,
}

impl Default for WindowSpec {
    fn default() -> Self {
        Self {
            layer: Layer::Top,
            namespace: "panel".to_string(),
            anchors: Anchors::ALL,
            size: None,
            margins: Margins::ZERO,
            exclusive_zone: None,
            keyboard_interactivity: KeyboardInteractivity::None,
            output: None,
            scale: 1.0,
            xdg: false,
        }
    }
}

impl WindowSpec {
    /// Create a spec with defaults and the given namespace.
    pub fn for_namespace(namespace: impl Into<String>) -> Self {
        let namespace = namespace.into();
        let class = NamespaceClass::from_namespace(&namespace);
        Self {
            namespace,
            layer: class.default_layer(),
            anchors: class.default_anchors(),
            keyboard_interactivity: class.default_keyboard_interactivity(),
            exclusive_zone: class.default_exclusive_zone(),
            xdg: class.kind() == SurfaceKind::Utility,
            ..Self::default()
        }
    }

    /// Builder helper: set the layer.
    pub fn with_layer(mut self, layer: Layer) -> Self {
        self.layer = layer;
        self
    }

    /// Builder helper: set the anchors.
    pub fn with_anchors(mut self, anchors: Anchors) -> Self {
        self.anchors = anchors;
        self
    }

    /// Builder helper: set the requested size.
    pub fn with_size(mut self, width: u32, height: u32) -> Self {
        self.size = Some((width, height));
        self
    }

    /// Builder helper: set margins.
    pub fn with_margins(mut self, margins: Margins) -> Self {
        self.margins = margins;
        self
    }

    /// Builder helper: set the exclusive zone.
    pub fn with_exclusive_zone(mut self, zone: i32) -> Self {
        self.exclusive_zone = Some(zone);
        self
    }

    /// Builder helper: set keyboard interactivity.
    pub fn with_keyboard_interactivity(mut self, mode: KeyboardInteractivity) -> Self {
        self.keyboard_interactivity = mode;
        self
    }

    /// Builder helper: target an output connector name.
    pub fn with_output(mut self, output: impl Into<String>) -> Self {
        self.output = Some(output.into());
        self
    }

    /// Builder helper: set the base scale factor.
    pub fn with_scale(mut self, scale: f32) -> Self {
        self.scale = scale;
        self
    }

    /// Namespace classification for this spec.
    pub fn namespace_class(&self) -> NamespaceClass {
        NamespaceClass::from_namespace(&self.namespace)
    }

    /// Protocol role family for this spec.
    pub fn kind(&self) -> SurfaceKind {
        if self.xdg {
            SurfaceKind::Utility
        } else if self.namespace_class() == NamespaceClass::Popup {
            SurfaceKind::Popup
        } else {
            SurfaceKind::Layer
        }
    }

    /// Stable identity used by the surface pool for recycling.
    pub fn pool_key(&self) -> crate::pool::SurfaceKey {
        crate::pool::SurfaceKey {
            kind: self.kind(),
            namespace: self.namespace.clone(),
            layer: self.layer,
        }
    }

    /// Validate and normalize the spec into wire-level configuration.
    pub fn resolve(&self) -> Result<ResolvedSpec, SpecError> {
        if !self.scale.is_finite() || self.scale <= 0.0 {
            return Err(SpecError::InvalidScale(self.scale));
        }
        if let Some(zone) = self.exclusive_zone {
            if zone < -1 {
                return Err(SpecError::InvalidExclusiveZone(zone));
            }
        }
        let (width, height) = self.size.unwrap_or((0, 0));
        if matches!(self.kind(), SurfaceKind::Utility | SurfaceKind::Popup) {
            // xdg surfaces have no layer-shell anchor constraint, exclusive
            // zone or margins; keep them neutral.
            return Ok(ResolvedSpec {
                layer: self.layer,
                namespace: self.namespace.clone(),
                anchors: self.anchors,
                width,
                height,
                margins: Margins::ZERO,
                exclusive_zone: 0,
                keyboard_interactivity: self.keyboard_interactivity,
                output: self.output.clone(),
                scale: self.scale,
                xdg: self.xdg,
            });
        }
        if width == 0 && !self.anchors.spans_horizontal() {
            return Err(SpecError::ZeroWidthWithoutOppositeAnchors);
        }
        if height == 0 && !self.anchors.spans_vertical() {
            return Err(SpecError::ZeroHeightWithoutOppositeAnchors);
        }
        let mut exclusive_zone = self.exclusive_zone.unwrap_or(0);
        if exclusive_zone > 0 && !self.anchors.supports_positive_exclusive_zone() {
            exclusive_zone = 0;
        }
        Ok(ResolvedSpec {
            layer: self.layer,
            namespace: self.namespace.clone(),
            anchors: self.anchors,
            width,
            height,
            margins: self.margins.effective_for(self.anchors),
            exclusive_zone,
            keyboard_interactivity: self.keyboard_interactivity,
            output: self.output.clone(),
            scale: self.scale,
            xdg: self.xdg,
        })
    }
}

/// Normalized configuration ready to be sent over the wire.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedSpec {
    pub layer: Layer,
    pub namespace: String,
    pub anchors: Anchors,
    pub width: u32,
    pub height: u32,
    pub margins: Margins,
    pub exclusive_zone: i32,
    pub keyboard_interactivity: KeyboardInteractivity,
    pub output: Option<String>,
    pub scale: f32,
    pub xdg: bool,
}

impl ResolvedSpec {
    /// Requested logical size (`0` in an axis means compositor-decided).
    pub const fn requested_size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// Wire-protocol layer value.
    pub const fn layer_value(&self) -> u32 {
        self.layer.as_u32()
    }

    /// Wire-protocol anchor bitfield.
    pub const fn anchors_value(&self) -> u32 {
        self.anchors.bits_u32()
    }

    /// Wire-protocol keyboard interactivity value.
    pub const fn keyboard_interactivity_value(&self) -> u32 {
        self.keyboard_interactivity.as_u32()
    }

    /// Whether this spec maps to a layer-shell surface.
    pub fn kind(&self) -> SurfaceKind {
        if self.xdg {
            SurfaceKind::Utility
        } else if NamespaceClass::from_namespace(&self.namespace) == NamespaceClass::Popup {
            SurfaceKind::Popup
        } else {
            SurfaceKind::Layer
        }
    }
}

/// Errors produced while validating a [`WindowSpec`].
#[derive(Debug, Clone, PartialEq)]
pub enum SpecError {
    ZeroWidthWithoutOppositeAnchors,
    ZeroHeightWithoutOppositeAnchors,
    InvalidExclusiveZone(i32),
    InvalidScale(f32),
}

impl fmt::Display for SpecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SpecError::ZeroWidthWithoutOppositeAnchors => write!(
                f,
                "zero width requires both left and right anchors"
            ),
            SpecError::ZeroHeightWithoutOppositeAnchors => write!(
                f,
                "zero height requires both top and bottom anchors"
            ),
            SpecError::InvalidExclusiveZone(zone) => {
                write!(f, "exclusive zone must be >= -1 (got {zone})")
            }
            SpecError::InvalidScale(scale) => {
                write!(f, "scale must be finite and positive (got {scale})")
            }
        }
    }
}

impl std::error::Error for SpecError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layer_round_trips_wire_values() {
        for layer in Layer::ALL {
            assert_eq!(Layer::from_u32(layer.as_u32()), Some(layer));
        }
        assert_eq!(Layer::from_u32(4), None);
        assert_eq!(Layer::default(), Layer::Top);
    }

    #[test]
    fn anchor_bit_operations_match_protocol() {
        assert_eq!(Anchors::TOP.bits(), 1);
        assert_eq!(Anchors::BOTTOM.bits(), 2);
        assert_eq!(Anchors::LEFT.bits(), 4);
        assert_eq!(Anchors::RIGHT.bits(), 8);
        assert_eq!(Anchors::from_bits(15), Some(Anchors::ALL));
        assert_eq!(Anchors::from_bits(16), None);
        let combined = Anchors::TOP | Anchors::LEFT;
        assert!(combined.contains(Anchors::TOP));
        assert!(!combined.contains(Anchors::RIGHT));
        assert!(combined.intersects(Anchors::LEFT | Anchors::BOTTOM));
        assert_eq!((Anchors::ALL & Anchors::TOP).bits(), 1);
        assert_eq!((!Anchors::TOP).bits(), 0x0e);
    }

    #[test]
    fn positive_exclusive_zone_rules() {
        assert!(Anchors::TOP.supports_positive_exclusive_zone());
        assert!((Anchors::TOP | Anchors::LEFT | Anchors::RIGHT).supports_positive_exclusive_zone());
        assert!(Anchors::LEFT.supports_positive_exclusive_zone());
        assert!((Anchors::LEFT | Anchors::TOP | Anchors::BOTTOM).supports_positive_exclusive_zone());

        assert!(!Anchors::NONE.supports_positive_exclusive_zone());
        assert!(!(Anchors::TOP | Anchors::LEFT).supports_positive_exclusive_zone());
        assert!(!(Anchors::TOP | Anchors::BOTTOM).supports_positive_exclusive_zone());
        assert!(!Anchors::ALL.supports_positive_exclusive_zone());
    }

    #[test]
    fn margins_only_apply_to_anchored_edges() {
        let margins = Margins::new(1, 2, 3, 4);
        let effective = margins.effective_for(Anchors::TOP | Anchors::LEFT);
        assert_eq!(effective, Margins::new(1, 0, 0, 4));
        assert_eq!(margins.effective_for(Anchors::ALL), margins);
        assert_eq!(margins.vertical(), 4);
        assert_eq!(margins.horizontal(), 6);
    }

    #[test]
    fn spec_resolves_and_normalizes() {
        let spec = WindowSpec::for_namespace("panel")
            .with_size(1920, 32)
            .with_margins(Margins::new(0, 8, 0, 8))
            .with_exclusive_zone(32);
        let resolved = spec.resolve().unwrap();
        assert_eq!(resolved.layer, Layer::Top);
        assert_eq!(resolved.anchors, Anchors::TOP | Anchors::LEFT | Anchors::RIGHT);
        assert_eq!(resolved.width, 1920);
        assert_eq!(resolved.height, 32);
        // Bottom margin is zeroed because bottom is not anchored.
        assert_eq!(resolved.margins, Margins::new(0, 8, 0, 8));
        assert_eq!(resolved.exclusive_zone, 32);

        // Positive zone on a corner collapses to zero per protocol rules.
        let corner = WindowSpec::for_namespace("panel")
            .with_anchors(Anchors::TOP | Anchors::LEFT)
            .with_size(200, 100)
            .with_exclusive_zone(50);
        assert_eq!(corner.resolve().unwrap().exclusive_zone, 0);

        // -1 is preserved.
        let wallpaper = WindowSpec::for_namespace("wallpaper")
            .with_size(1920, 1080)
            .with_exclusive_zone(-1);
        assert_eq!(wallpaper.resolve().unwrap().exclusive_zone, -1);
    }

    #[test]
    fn spec_validation_rejects_bad_shapes() {
        let bad_width = WindowSpec::default()
            .with_anchors(Anchors::TOP | Anchors::LEFT)
            .with_size(0, 100);
        assert_eq!(
            bad_width.resolve(),
            Err(SpecError::ZeroWidthWithoutOppositeAnchors)
        );

        let bad_height = WindowSpec::default()
            .with_anchors(Anchors::LEFT | Anchors::RIGHT)
            .with_size(100, 0);
        assert_eq!(
            bad_height.resolve(),
            Err(SpecError::ZeroHeightWithoutOppositeAnchors)
        );

        let bad_zone = WindowSpec::default().with_exclusive_zone(-2);
        assert!(bad_zone.resolve().is_err());

        let bad_scale = WindowSpec::default().with_scale(0.0);
        assert_eq!(bad_scale.resolve(), Err(SpecError::InvalidScale(0.0)));
        let nan_scale = WindowSpec::default().with_scale(f32::NAN);
        assert!(nan_scale.resolve().is_err());
    }

    #[test]
    fn namespace_rules_cover_kwin_roles() {
        assert_eq!(NamespaceClass::from_namespace("panel"), NamespaceClass::Panel);
        assert_eq!(NamespaceClass::from_namespace("DOCK"), NamespaceClass::Dock);
        assert_eq!(NamespaceClass::from_namespace("utility"), NamespaceClass::Utility);
        assert_eq!(NamespaceClass::from_namespace("popup"), NamespaceClass::Popup);
        assert_eq!(
            NamespaceClass::from_namespace("wallpaper"),
            NamespaceClass::Wallpaper
        );
        assert_eq!(NamespaceClass::from_namespace("other"), NamespaceClass::Generic);

        let dock = WindowSpec::for_namespace("dock");
        assert_eq!(dock.kind(), SurfaceKind::Layer);
        assert_eq!(dock.layer, Layer::Top);
        assert_eq!(dock.anchors, Anchors::BOTTOM | Anchors::LEFT | Anchors::RIGHT);
        assert_eq!(dock.keyboard_interactivity, KeyboardInteractivity::None);
        assert!(dock.namespace_class().accepts_pointer());

        let utility = WindowSpec::for_namespace("utility");
        assert_eq!(utility.kind(), SurfaceKind::Utility);
        assert_eq!(utility.keyboard_interactivity, KeyboardInteractivity::OnDemand);
        assert_eq!(
            utility.namespace_class().exclusive_zone_policy(),
            ExclusiveZonePolicy::NotApplicable
        );

        let popup = WindowSpec::for_namespace("popup");
        assert_eq!(popup.kind(), SurfaceKind::Popup);
        assert_eq!(popup.layer, Layer::Overlay);
        assert_eq!(popup.keyboard_interactivity, KeyboardInteractivity::OnDemand);

        let wallpaper = WindowSpec::for_namespace("wallpaper");
        assert_eq!(wallpaper.layer, Layer::Background);
        assert_eq!(wallpaper.anchors, Anchors::ALL);
        assert_eq!(wallpaper.exclusive_zone, Some(-1));
        assert!(wallpaper.namespace_class().click_through_by_default());
        assert!(!wallpaper.namespace_class().accepts_pointer());
        assert_eq!(wallpaper.keyboard_interactivity, KeyboardInteractivity::None);
    }

    #[test]
    fn shell_namespace_classes_cover_corner_notch_visualizer() {
        assert_eq!(
            NamespaceClass::from_namespace("corner"),
            NamespaceClass::Corner
        );
        assert_eq!(
            NamespaceClass::from_namespace("corners"),
            NamespaceClass::Corner
        );
        assert_eq!(
            NamespaceClass::from_namespace("notch"),
            NamespaceClass::Notch
        );
        assert_eq!(
            NamespaceClass::from_namespace("visualizer"),
            NamespaceClass::Visualizer
        );

        let corner = WindowSpec::for_namespace("corner");
        assert_eq!(corner.layer, Layer::Overlay);
        assert_eq!(corner.anchors, Anchors::ALL);
        assert_eq!(corner.keyboard_interactivity, KeyboardInteractivity::None);
        assert_eq!(corner.exclusive_zone, Some(0));
        assert!(corner.namespace_class().click_through_by_default());

        let notch = WindowSpec::for_namespace("notch");
        assert_eq!(notch.layer, Layer::Overlay);
        assert_eq!(notch.anchors, Anchors::TOP);
        assert!(!notch.namespace_class().click_through_by_default());

        let visualizer = WindowSpec::for_namespace("visualizer");
        assert_eq!(visualizer.layer, Layer::Bottom);
        assert_eq!(
            visualizer.anchors,
            Anchors::BOTTOM | Anchors::LEFT | Anchors::RIGHT
        );
        assert!(visualizer.namespace_class().click_through_by_default());
    }

    #[test]
    fn keyboard_interactivity_round_trips() {
        for mode in [
            KeyboardInteractivity::None,
            KeyboardInteractivity::Exclusive,
            KeyboardInteractivity::OnDemand,
        ] {
            assert_eq!(
                KeyboardInteractivity::from_u32(mode.as_u32()),
                Some(mode)
            );
        }
        assert_eq!(KeyboardInteractivity::from_u32(3), None);
        assert!(!KeyboardInteractivity::None.accepts_keyboard_focus());
        assert!(KeyboardInteractivity::OnDemand.accepts_keyboard_focus());
    }
}
