// SPDX-License-Identifier: AGPL-3.0-only
//! Pure-Rust scene graph independent of QML and the GPU backend.
//!
//! A [`Scene`] is an arena of nodes identified by [`NodeId`]. Each node has a
//! [`NodeKind`] (what it paints) and the common fields `transform`, `opacity`,
//! `clip`, `z`, `visible`, `size` and `children`.
//!
//! The tree can be traversed with [`Scene::resolve`], which produces a flat,
//! painter-ordered list of [`ResolvedNode`]s with inherited world transform,
//! opacity and clip already applied. Siblings are ordered by `z` ascending
//! with a stable sort, so nodes with equal `z` keep their insertion order.

use crate::color::{Color, Gradient};
use crate::image::ImageData;
use crate::shape::ShapePath;
use crate::text::TextStyle;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

/// Handle to a node inside a [`Scene`]. Handles carry a generation counter so
/// removing a node invalidates stale handles.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct NodeId {
    pub(crate) index: u32,
    pub(crate) generation: u32,
}

impl NodeId {
    pub(crate) fn index(self) -> usize {
        self.index as usize
    }
}

/// A 2D affine transform stored row-major:
/// `x' = m00*x + m01*y + tx`, `y' = m10*x + m11*y + ty`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Affine2D {
    pub m00: f32,
    pub m01: f32,
    pub m10: f32,
    pub m11: f32,
    pub tx: f32,
    pub ty: f32,
}

impl Default for Affine2D {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Affine2D {
    pub const IDENTITY: Affine2D = Affine2D {
        m00: 1.0,
        m01: 0.0,
        m10: 0.0,
        m11: 1.0,
        tx: 0.0,
        ty: 0.0,
    };

    pub const fn translation(x: f32, y: f32) -> Self {
        Self {
            m00: 1.0,
            m01: 0.0,
            m10: 0.0,
            m11: 1.0,
            tx: x,
            ty: y,
        }
    }

    pub const fn scale(sx: f32, sy: f32) -> Self {
        Self {
            m00: sx,
            m01: 0.0,
            m10: 0.0,
            m11: sy,
            tx: 0.0,
            ty: 0.0,
        }
    }

    pub fn rotation(radians: f32) -> Self {
        let (s, c) = radians.sin_cos();
        Self {
            m00: c,
            m01: -s,
            m10: s,
            m11: c,
            tx: 0.0,
            ty: 0.0,
        }
    }

    /// Composes `self` after `child`: the result applies `child` first, then
    /// `self`.
    pub fn then(self, child: Affine2D) -> Affine2D {
        Affine2D {
            m00: self.m00 * child.m00 + self.m01 * child.m10,
            m01: self.m00 * child.m01 + self.m01 * child.m11,
            m10: self.m10 * child.m00 + self.m11 * child.m10,
            m11: self.m10 * child.m01 + self.m11 * child.m11,
            tx: self.m00 * child.tx + self.m01 * child.ty + self.tx,
            ty: self.m10 * child.tx + self.m11 * child.ty + self.ty,
        }
    }

    /// Convenience alias for `self.then(child)`.
    pub fn mul(self, child: Affine2D) -> Affine2D {
        self.then(child)
    }

    pub fn transform_point(self, p: [f32; 2]) -> [f32; 2] {
        [
            self.m00 * p[0] + self.m01 * p[1] + self.tx,
            self.m10 * p[0] + self.m11 * p[1] + self.ty,
        ]
    }

    /// Transforms a local rectangle `[0, 0, w, h]` into a world-space axis
    /// aligned bounding box.
    pub fn transform_rect(self, x: f32, y: f32, w: f32, h: f32) -> RectF {
        let corners = [
            self.transform_point([x, y]),
            self.transform_point([x + w, y]),
            self.transform_point([x, y + h]),
            self.transform_point([x + w, y + h]),
        ];
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for p in corners {
            min_x = min_x.min(p[0]);
            min_y = min_y.min(p[1]);
            max_x = max_x.max(p[0]);
            max_y = max_y.max(p[1]);
        }
        RectF {
            x: min_x,
            y: min_y,
            width: (max_x - min_x).max(0.0),
            height: (max_y - min_y).max(0.0),
        }
    }

    /// Returns the linear part only.
    pub fn linear(self) -> [f32; 4] {
        [self.m00, self.m01, self.m10, self.m11]
    }
}

/// Local transform of a node: scale, then rotate, then translate.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform {
    pub translation: [f32; 2],
    pub scale: [f32; 2],
    pub rotation: f32,
}

impl Default for Transform {
    fn default() -> Self {
        Self {
            translation: [0.0, 0.0],
            scale: [1.0, 1.0],
            rotation: 0.0,
        }
    }
}

impl Transform {
    pub fn identity() -> Self {
        Self::default()
    }

    pub fn translation(mut self, x: f32, y: f32) -> Self {
        self.translation = [x, y];
        self
    }

    pub fn scale(mut self, sx: f32, sy: f32) -> Self {
        self.scale = [sx, sy];
        self
    }

    /// Rotation in radians.
    pub fn rotation(mut self, radians: f32) -> Self {
        self.rotation = radians;
        self
    }

    /// Builds the affine matrix: `T * R * S`.
    pub fn to_affine(self) -> Affine2D {
        let (s, c) = self.rotation.sin_cos();
        Affine2D {
            m00: c * self.scale[0],
            m01: -s * self.scale[1],
            m10: s * self.scale[0],
            m11: c * self.scale[1],
            tx: self.translation[0],
            ty: self.translation[1],
        }
    }
}

/// An optional local-space clip rectangle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ClipRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl ClipRect {
    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub const fn full(width: f32, height: f32) -> Self {
        Self::new(0.0, 0.0, width, height)
    }
}

/// Axis-aligned rectangle in world pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RectF {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl RectF {
    pub fn right(&self) -> f32 {
        self.x + self.width
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.height
    }

    pub fn is_empty(&self) -> bool {
        self.width <= 0.0 || self.height <= 0.0
    }

    pub fn intersect(&self, other: &RectF) -> RectF {
        let x0 = self.x.max(other.x);
        let y0 = self.y.max(other.y);
        let x1 = self.right().min(other.right());
        let y1 = self.bottom().min(other.bottom());
        RectF {
            x: x0,
            y: y0,
            width: (x1 - x0).max(0.0),
            height: (y1 - y0).max(0.0),
        }
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && y >= self.y && x < self.right() && y < self.bottom()
    }
}

/// Border of a rectangle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Border {
    pub width: f32,
    pub color: Color,
}

impl Border {
    pub fn new(width: f32, color: Color) -> Self {
        Self {
            width: width.max(0.0),
            color,
        }
    }
}

/// How an image is fitted into the node's `size`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImageFit {
    /// Stretch to fill the node.
    Fill,
    /// Preserve aspect ratio, fit inside the node (letterbox).
    Contain,
    /// Preserve aspect ratio, fill the node (crop).
    Cover,
    /// Draw at natural pixel size, anchored top-left.
    None,
    /// Like `Contain` but never upscale.
    ScaleDown,
    /// Repeat the texture across the node.
    Tile,
}

/// Source of an image paint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImageSource {
    /// Load from a file path.
    Path(PathBuf),
    /// In-memory encoded bytes (PNG/JPEG/...); `key` identifies the resource
    /// in the cache and should be stable between frames.
    Bytes { key: String, data: Arc<[u8]> },
    /// Remote or custom URL; only loaded when an `ImageLoader` is installed
    /// on the cache/renderer. Never triggers network I/O by default.
    Url(String),
}

impl ImageSource {
    pub fn from_path(path: impl Into<PathBuf>) -> Self {
        Self::Path(path.into())
    }

    pub fn from_bytes(key: impl Into<String>, data: impl Into<Vec<u8>>) -> Self {
        Self::Bytes {
            key: key.into(),
            data: Arc::from(data.into()),
        }
    }

    pub fn from_url(url: impl Into<String>) -> Self {
        Self::Url(url.into())
    }

    /// Stable cache key for this source.
    pub fn cache_key(&self) -> String {
        match self {
            ImageSource::Path(p) => format!("path:{}", p.display()),
            ImageSource::Bytes { key, .. } => format!("bytes:{key}"),
            ImageSource::Url(url) => format!("url:{url}"),
        }
    }
}

/// Offscreen effect applied to a node and its subtree (maps QML
/// `MultiEffect` / `layer.effect`). `blur` and `shadow_blur` are normalized
/// `0..=1` factors scaled by `blur_max` pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Effect {
    pub blur_enabled: bool,
    pub blur: f32,
    pub blur_max: f32,
    pub shadow_enabled: bool,
    pub shadow_color: Color,
    pub shadow_opacity: f32,
    pub shadow_blur: f32,
    pub shadow_offset: [f32; 2],
    pub brightness: f32,
    pub contrast: f32,
    pub saturation: f32,
    pub colorization: f32,
    pub colorization_color: Color,
}

impl Default for Effect {
    fn default() -> Self {
        Self {
            blur_enabled: true,
            blur: 0.0,
            blur_max: 32.0,
            shadow_enabled: false,
            shadow_color: Color::BLACK,
            shadow_opacity: 1.0,
            shadow_blur: 0.0,
            shadow_offset: [0.0, 0.0],
            brightness: 0.0,
            contrast: 0.0,
            saturation: 1.0,
            colorization: 0.0,
            colorization_color: Color::WHITE,
        }
    }
}

impl Effect {
    /// Effective content blur radius in pixels.
    pub fn blur_radius_px(&self) -> f32 {
        if !self.blur_enabled {
            return 0.0;
        }
        self.blur.clamp(0.0, 1.0) * self.blur_max.max(0.0)
    }

    /// Effective shadow blur radius in pixels.
    pub fn shadow_blur_radius_px(&self) -> f32 {
        self.shadow_blur.clamp(0.0, 1.0) * self.blur_max.max(0.0)
    }

    pub fn has_color_adjustments(&self) -> bool {
        self.brightness.abs() > 1e-4
            || self.contrast.abs() > 1e-4
            || (self.saturation - 1.0).abs() > 1e-4
            || self.colorization.abs() > 1e-4
    }
}

/// Offscreen alpha mask attached to a node (QML `MultiEffect.maskSource` /
/// `ShaderEffectSource`-style capture). The mask scene is rendered into a
/// layer with the node's transform origin and its alpha multiplies the node's
/// rendered output. `invert` inverts the mask alpha.
#[derive(Clone, Debug)]
pub struct MaskDef {
    pub scene: Scene,
    pub invert: bool,
}

/// Captured offscreen scene for `ShaderEffectSource` and `ShaderEffect`
/// sampler inputs. The scene is rendered into an offscreen texture of
/// `texture_size` and sampled by name from user shaders.
#[derive(Clone, Debug)]
pub struct CaptureDef {
    /// Stable key used to share one capture between a source item and any
    /// shader sampling it in the same frame.
    pub key: String,
    pub scene: Scene,
    pub texture_size: [u32; 2],
    pub live: bool,
    pub hide_source: bool,
    pub recursive: bool,
    /// Monotonic refresh generation; changed by `update()`/`scheduleUpdate()`.
    pub generation: u64,
}

/// Source of a `ShaderEffect` sampler2D binding.
#[derive(Clone, Debug)]
pub enum ShaderTextureSource {
    Capture(Box<CaptureDef>),
    Image(ImageSource),
}

/// One named texture input bound to a `ShaderEffect` sampler2D property.
#[derive(Clone, Debug)]
pub struct ShaderTextureBinding {
    pub name: String,
    pub source: ShaderTextureSource,
}

/// Blur kernel selection for advanced GraphicalEffects blur effects.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum BlurMode {
    #[default]
    Isotropic,
    Directional,
    Zoom,
    Radial,
    Masked,
}

/// Advanced effect parameters used by `MultiEffect` padding and
/// `Qt5Compat.GraphicalEffects` color/blend/transform effects. Kept separate
/// from [`Effect`] so existing scene/effect callers remain source compatible.
#[derive(Clone, Debug)]
pub struct EffectParams {
    /// Advanced composite operation selector: 0 normal, 1 blend,
    /// 2 displacement, 3 magnifier, 4 perspective, 5 inner shadow,
    /// 6 threshold, 7 zoom blur, 8 radial blur, 9 masked blur.
    pub op: u8,
    /// Extend the offscreen layer bounds to include blur/shadow padding.
    pub auto_padding: bool,
    /// Optional explicit padding rectangle `[x, y, w, h]` in local coordinates.
    pub padding_rect: Option<[f32; 4]>,
    /// GammaAdjust gamma (1.0 is identity).
    pub gamma: f32,
    /// Levels `[minimumInput, maximumInput, minimumOutput, maximumOutput]`.
    pub levels: [f32; 4],
    /// Threshold cutoff and smoothness in `0..=1`.
    pub threshold: f32,
    pub threshold_smoothness: f32,
    /// Blend mode index (Qt5Compat.Blend enum, 0 = Normal).
    pub blend_mode: i32,
    /// DisplacementMap scale.
    pub displacement: f32,
    /// Magnifier parameters.
    pub magnifier_zoom: f32,
    pub magnifier_radius: f32,
    /// Perspective homography matrix (row-major 3x3, identity by default).
    pub perspective: [f32; 9],
    pub perspective_grid: bool,
    /// True for InnerShadow (directional inner shadow rather than DropShadow).
    pub inner_shadow: bool,
    /// Directional / radial / masked blur selection.
    pub blur_mode: BlurMode,
    /// DirectionalBlur angle in radians.
    pub direction_angle: f32,
    /// ZoomBlur length (fraction of radius / pixels) and offset.
    pub zoom_length: f32,
    pub zoom_offset: [f32; 2],
    /// RadialBlur angle in degrees.
    pub radial_angle: f32,
    /// Auxiliary captured scene (foregroundSource, displacementSource,
    /// maskSource) rendered into the effect's second composite texture.
    pub aux_scene: Option<Scene>,
    /// MaskedBlur maximum radius in pixels.
    pub mask_blur_radius: f32,
}

impl Default for EffectParams {
    fn default() -> Self {
        Self {
            op: 0,
            auto_padding: true,
            padding_rect: None,
            gamma: 1.0,
            levels: [0.0, 1.0, 0.0, 1.0],
            threshold: 0.0,
            threshold_smoothness: 0.0,
            blend_mode: 0,
            displacement: 0.0,
            magnifier_zoom: 1.0,
            magnifier_radius: 0.0,
            perspective: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
            perspective_grid: false,
            inner_shadow: false,
            blur_mode: BlurMode::Isotropic,
            direction_angle: 0.0,
            zoom_length: 0.0,
            zoom_offset: [0.0, 0.0],
            radial_angle: 0.0,
            aux_scene: None,
            mask_blur_radius: 0.0,
        }
    }
}

impl EffectParams {
    pub fn is_advanced(&self) -> bool {
        self.op != 0
            || self.inner_shadow
            || self.blur_mode != BlurMode::Isotropic
            || (self.gamma - 1.0).abs() > 1e-4
            || self.levels != [0.0, 1.0, 0.0, 1.0]
            || self.threshold.abs() > 1e-4
            || self.threshold_smoothness.abs() > 1e-4
            || self.blend_mode != 0
            || self.displacement.abs() > 1e-4
            || (self.magnifier_zoom - 1.0).abs() > 1e-4
            || self.magnifier_radius > 0.0
            || self.perspective_grid
            || self.perspective != [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]
            || self.aux_scene.is_some()
    }
}

/// What a node paints.
#[derive(Clone, Debug, PartialEq)]
pub enum NodeKind {
    /// Transparent container; useful for transforms, clipping and opacity.
    Group,
    /// Rounded rectangle with optional border and gradient.
    Rect {
        color: Color,
        radius: f32,
        border: Option<Border>,
        gradient: Option<Gradient>,
    },
    /// Shaped text.
    Text {
        text: String,
        style: TextStyle,
        color: Color,
    },
    /// Image fitted into the node's `size`.
    Image { source: ImageSource, fit: ImageFit },
    /// User WGSL shader drawing into the node's rectangle.
    Shader { wgsl: String, uniforms: Vec<f32> },
    /// Vector shape composed of one or more `ShapePath`s.
    Shape { paths: Vec<ShapePath> },
    /// Video frame texture (tightly packed RGBA8) fitted into the node's size.
    Video {
        key: String,
        frame: Option<ImageData>,
        sequence: u64,
        fit: ImageFit,
    },
}

/// A node in the scene arena.
#[derive(Clone, Debug)]
pub struct Node {
    pub kind: NodeKind,
    pub parent: Option<NodeId>,
    pub children: Vec<NodeId>,
    pub transform: Transform,
    pub opacity: f32,
    pub clip: Option<ClipRect>,
    pub z: i32,
    pub visible: bool,
    /// Optional offscreen effect applied to this node and its subtree.
    pub effect: Option<Effect>,
    /// Optional offscreen alpha mask applied after the effect.
    pub mask: Option<Box<MaskDef>>,
    /// Optional advanced effect parameters (padding, color levels, blend...).
    pub effect_params: Option<Box<EffectParams>>,
    /// Optional captured source scene (`ShaderEffectSource`).
    pub capture: Option<Box<CaptureDef>>,
    /// Sampler2D texture inputs for `Shader` nodes.
    pub shader_textures: Vec<ShaderTextureBinding>,
    /// Size in local pixels, used by rects/images/shaders and as the default
    /// clip bounds.
    pub size: [f32; 2],
}

impl Node {
    fn new(kind: NodeKind, parent: Option<NodeId>) -> Self {
        Self {
            kind,
            parent,
            children: Vec::new(),
            transform: Transform::default(),
            opacity: 1.0,
            clip: None,
            z: 0,
            visible: true,
            effect: None,
            mask: None,
            effect_params: None,
            capture: None,
            shader_textures: Vec::new(),
            size: [0.0, 0.0],
        }
    }
}

#[derive(Clone, Debug)]
struct Slot {
    generation: u32,
    node: Option<Node>,
}

/// Arena-backed scene graph.
#[derive(Default, Clone, Debug)]
pub struct Scene {
    slots: Vec<Slot>,
    roots: Vec<NodeId>,
    free: Vec<u32>,
    live: usize,
    /// Optional rounded-corner radius (local pixels) for a node's clip rect.
    clip_radii: HashMap<NodeId, f32>,
}

impl Scene {
    pub fn new() -> Self {
        Self::default()
    }

    /// Number of live nodes.
    pub fn len(&self) -> usize {
        self.live
    }

    pub fn is_empty(&self) -> bool {
        self.live == 0
    }

    /// Adds a node under `parent` (or as a root when `None`). Panics if
    /// `parent` does not belong to this scene.
    pub fn push_node(&mut self, parent: Option<NodeId>, kind: NodeKind) -> NodeId {
        if let Some(pid) = parent {
            assert!(
                self.node(pid).is_some(),
                "push_node: parent {pid:?} is not a live node in this scene"
            );
        }
        let index = if let Some(idx) = self.free.pop() {
            idx
        } else {
            let idx = self.slots.len() as u32;
            self.slots.push(Slot {
                generation: 0,
                node: None,
            });
            idx
        };
        let generation = self.slots[index as usize].generation;
        let id = NodeId { index, generation };
        self.slots[index as usize].node = Some(Node::new(kind, parent));
        match parent {
            Some(pid) => {
                if let Some(p) = self.slots[pid.index() as usize].node.as_mut() {
                    p.children.push(id);
                }
            }
            None => self.roots.push(id),
        }
        self.live += 1;
        id
    }

    /// Convenience: adds a `Group` node.
    pub fn push_group(&mut self, parent: Option<NodeId>) -> NodeId {
        self.push_node(parent, NodeKind::Group)
    }

    fn is_live(&self, id: NodeId) -> bool {
        self.slots
            .get(id.index())
            .and_then(|s| s.node.as_ref().map(|_| s.generation == id.generation))
            .unwrap_or(false)
    }

    pub fn node(&self, id: NodeId) -> Option<&Node> {
        let slot = self.slots.get(id.index())?;
        if slot.generation != id.generation {
            return None;
        }
        slot.node.as_ref()
    }

    fn node_mut(&mut self, id: NodeId) -> Option<&mut Node> {
        let slot = self.slots.get_mut(id.index())?;
        if slot.generation != id.generation {
            return None;
        }
        slot.node.as_mut()
    }

    /// Replaces a node's kind.
    pub fn set_kind(&mut self, id: NodeId, kind: NodeKind) -> bool {
        match self.node_mut(id) {
            Some(n) => {
                n.kind = kind;
                true
            }
            None => false,
        }
    }

    pub fn set_transform(&mut self, id: NodeId, transform: Transform) -> bool {
        match self.node_mut(id) {
            Some(n) => {
                n.transform = transform;
                true
            }
            None => false,
        }
    }

    pub fn set_translation(&mut self, id: NodeId, x: f32, y: f32) -> bool {
        match self.node_mut(id) {
            Some(n) => {
                n.transform.translation = [x, y];
                true
            }
            None => false,
        }
    }

    pub fn set_scale(&mut self, id: NodeId, sx: f32, sy: f32) -> bool {
        match self.node_mut(id) {
            Some(n) => {
                n.transform.scale = [sx, sy];
                true
            }
            None => false,
        }
    }

    /// Rotation in radians.
    pub fn set_rotation(&mut self, id: NodeId, radians: f32) -> bool {
        match self.node_mut(id) {
            Some(n) => {
                n.transform.rotation = radians;
                true
            }
            None => false,
        }
    }

    pub fn set_opacity(&mut self, id: NodeId, opacity: f32) -> bool {
        match self.node_mut(id) {
            Some(n) => {
                n.opacity = opacity.clamp(0.0, 1.0);
                true
            }
            None => false,
        }
    }

    pub fn set_clip(&mut self, id: NodeId, clip: Option<ClipRect>) -> bool {
        match self.node_mut(id) {
            Some(n) => {
                n.clip = clip;
                true
            }
            None => false,
        }
    }

    /// Sets (or clears) the corner radius applied to this node's clip rect.
    /// A radius of zero keeps a plain rectangular clip.
    pub fn set_clip_radius(&mut self, id: NodeId, radius: f32) -> bool {
        if !self.is_live(id) {
            return false;
        }
        let radius = if radius.is_finite() {
            radius.max(0.0)
        } else {
            0.0
        };
        if radius > 0.0 {
            self.clip_radii.insert(id, radius);
        } else {
            self.clip_radii.remove(&id);
        }
        true
    }

    /// Returns the local rounded-clip radius for `id` (0 when rectangular).
    pub fn clip_radius(&self, id: NodeId) -> f32 {
        self.clip_radii.get(&id).copied().unwrap_or(0.0)
    }

    /// Convenience setter for a rounded clip rect (clip + corner radius).
    pub fn set_rounded_clip(&mut self, id: NodeId, clip: Option<ClipRect>, radius: f32) -> bool {
        self.set_clip(id, clip) && self.set_clip_radius(id, radius)
    }

    pub fn set_z(&mut self, id: NodeId, z: i32) -> bool {
        match self.node_mut(id) {
            Some(n) => {
                n.z = z;
                true
            }
            None => false,
        }
    }

    pub fn set_visible(&mut self, id: NodeId, visible: bool) -> bool {
        match self.node_mut(id) {
            Some(n) => {
                n.visible = visible;
                true
            }
            None => false,
        }
    }

    /// Sets (or clears) the offscreen effect applied to a node's subtree.
    pub fn set_effect(&mut self, id: NodeId, effect: Option<Effect>) -> bool {
        match self.node_mut(id) {
            Some(n) => {
                n.effect = effect;
                true
            }
            None => false,
        }
    }

    /// Attaches or clears an offscreen alpha mask on a node.
    pub fn set_mask(&mut self, id: NodeId, mask: Option<MaskDef>) -> bool {
        let Some(slot) = self.slots.get_mut(id.index()) else {
            return false;
        };
        if slot.generation != id.generation {
            return false;
        }
        if let Some(node) = slot.node.as_mut() {
            node.mask = mask.map(Box::new);
            true
        } else {
            false
        }
    }
    /// Sets (or clears) advanced effect parameters on a node.
    pub fn set_effect_params(&mut self, id: NodeId, params: Option<EffectParams>) -> bool {
        match self.node_mut(id) {
            Some(n) => {
                n.effect_params = params.map(Box::new);
                true
            }
            None => false,
        }
    }

    /// Attaches or clears an offscreen source capture on a node.
    pub fn set_capture(&mut self, id: NodeId, capture: Option<CaptureDef>) -> bool {
        match self.node_mut(id) {
            Some(n) => {
                n.capture = capture.map(Box::new);
                true
            }
            None => false,
        }
    }

    /// Sets sampler2D texture bindings for a `Shader` node.
    pub fn set_shader_textures(&mut self, id: NodeId, textures: Vec<ShaderTextureBinding>) -> bool {
        match self.node_mut(id) {
            Some(n) if matches!(n.kind, NodeKind::Shader { .. }) => {
                n.shader_textures = textures;
                true
            }
            _ => false,
        }
    }

    pub fn set_shape_paths(&mut self, id: NodeId, paths: Vec<ShapePath>) -> bool {
        match self.node_mut(id) {
            Some(n) => match &mut n.kind {
                NodeKind::Shape { paths: p } => {
                    *p = paths;
                    true
                }
                _ => false,
            },
            None => false,
        }
    }

    /// Replaces the RGBA frame of a video node.
    pub fn set_video_frame(&mut self, id: NodeId, frame: Option<ImageData>, sequence: u64) -> bool {
        match self.node_mut(id) {
            Some(n) => match &mut n.kind {
                NodeKind::Video {
                    frame: f,
                    sequence: s,
                    ..
                } => {
                    *f = frame;
                    *s = sequence;
                    true
                }
                _ => false,
            },
            None => false,
        }
    }

    pub fn set_size(&mut self, id: NodeId, width: f32, height: f32) -> bool {
        match self.node_mut(id) {
            Some(n) => {
                n.size = [width, height];
                true
            }
            None => false,
        }
    }

    pub fn set_color(&mut self, id: NodeId, color: Color) -> bool {
        match self.node_mut(id) {
            Some(n) => match &mut n.kind {
                NodeKind::Rect { color: c, .. } | NodeKind::Text { color: c, .. } => {
                    *c = color;
                    true
                }
                _ => false,
            },
            None => false,
        }
    }

    pub fn set_radius(&mut self, id: NodeId, radius: f32) -> bool {
        match self.node_mut(id) {
            Some(n) => match &mut n.kind {
                NodeKind::Rect { radius: r, .. } => {
                    *r = radius.max(0.0);
                    true
                }
                _ => false,
            },
            None => false,
        }
    }

    pub fn set_border(&mut self, id: NodeId, border: Option<Border>) -> bool {
        match self.node_mut(id) {
            Some(n) => match &mut n.kind {
                NodeKind::Rect { border: b, .. } => {
                    *b = border;
                    true
                }
                _ => false,
            },
            None => false,
        }
    }

    pub fn set_gradient(&mut self, id: NodeId, gradient: Option<Gradient>) -> bool {
        match self.node_mut(id) {
            Some(n) => match &mut n.kind {
                NodeKind::Rect { gradient: g, .. } => {
                    *g = gradient;
                    true
                }
                _ => false,
            },
            None => false,
        }
    }

    pub fn set_text(&mut self, id: NodeId, text: impl Into<String>) -> bool {
        match self.node_mut(id) {
            Some(n) => match &mut n.kind {
                NodeKind::Text { text: t, .. } => {
                    *t = text.into();
                    true
                }
                _ => false,
            },
            None => false,
        }
    }

    pub fn set_text_style(&mut self, id: NodeId, style: TextStyle) -> bool {
        match self.node_mut(id) {
            Some(n) => match &mut n.kind {
                NodeKind::Text { style: s, .. } => {
                    *s = style;
                    true
                }
                _ => false,
            },
            None => false,
        }
    }

    pub fn set_image_source(&mut self, id: NodeId, source: ImageSource) -> bool {
        match self.node_mut(id) {
            Some(n) => match &mut n.kind {
                NodeKind::Image { source: s, .. } => {
                    *s = source;
                    true
                }
                _ => false,
            },
            None => false,
        }
    }

    pub fn set_image_fit(&mut self, id: NodeId, fit: ImageFit) -> bool {
        match self.node_mut(id) {
            Some(n) => match &mut n.kind {
                NodeKind::Image { fit: f, .. } => {
                    *f = fit;
                    true
                }
                _ => false,
            },
            None => false,
        }
    }

    pub fn set_shader(&mut self, id: NodeId, wgsl: impl Into<String>, uniforms: Vec<f32>) -> bool {
        match self.node_mut(id) {
            Some(n) => match &mut n.kind {
                NodeKind::Shader {
                    wgsl: w,
                    uniforms: u,
                } => {
                    *w = wgsl.into();
                    *u = uniforms;
                    true
                }
                _ => false,
            },
            None => false,
        }
    }

    /// Removes a node and its whole subtree. Returns `true` if the node was
    /// live.
    pub fn remove(&mut self, id: NodeId) -> bool {
        if !self.is_live(id) {
            return false;
        }
        // Collect subtree iteratively.
        let mut stack = vec![id];
        let mut removed = Vec::new();
        while let Some(cur) = stack.pop() {
            if let Some(node) = self.node(cur) {
                stack.extend(node.children.iter().copied());
            }
            removed.push(cur);
        }
        if let Some(parent) = self.node(id).and_then(|n| n.parent) {
            if let Some(p) = self.node_mut(parent) {
                p.children.retain(|c| *c != id);
            }
        } else {
            self.roots.retain(|c| *c != id);
        }
        for rid in removed {
            let idx = rid.index();
            if self.slots[idx].node.is_some() {
                self.slots[idx].node = None;
                self.slots[idx].generation = self.slots[idx].generation.wrapping_add(1);
                self.free.push(rid.index);
                self.live -= 1;
                self.clip_radii.remove(&rid);
            }
        }
        true
    }

    /// Removes every node.
    pub fn clear(&mut self) {
        self.slots.clear();
        self.roots.clear();
        self.free.clear();
        self.live = 0;
        self.clip_radii.clear();
    }

    /// Root node ids in insertion order.
    pub fn roots(&self) -> &[NodeId] {
        &self.roots
    }

    /// Children of `id` in insertion order.
    pub fn children(&self, id: NodeId) -> &[NodeId] {
        self.node(id).map(|n| n.children.as_slice()).unwrap_or(&[])
    }

    /// Applies a uniform scale factor to every root transform. This is used
    /// when a scene authored in logical pixels is rendered into a physical
    /// (fractional DPR) buffer: root translations and scale factors are
    /// multiplied by `factor` while child geometry remains local.
    pub fn scale_all(&mut self, factor: f32) -> bool {
        if !factor.is_finite() || factor <= 0.0 {
            return false;
        }
        self.scale_all_xy(factor, factor)
    }

    /// Applies separate x/y scale factors to every root transform.
    pub fn scale_all_xy(&mut self, sx: f32, sy: f32) -> bool {
        if !sx.is_finite() || !sy.is_finite() || sx <= 0.0 || sy <= 0.0 {
            return false;
        }
        for idx in 0..self.slots.len() {
            let Some(node) = self.slots[idx].node.as_mut() else {
                continue;
            };
            if node.parent.is_some() {
                continue;
            }
            node.transform.translation[0] *= sx;
            node.transform.translation[1] *= sy;
            node.transform.scale[0] *= sx;
            node.transform.scale[1] *= sy;
        }
        true
    }

    /// Returns a scaled clone of the scene (logical -> physical pixels).
    ///
    /// The clone shares pixel buffers by moves of `Arc` handles (image
    /// payloads are `Arc<[u8]>`), so scaling a scene with video/image
    /// nodes per frame no longer memcpy's megabytes of pixels.
    pub fn scaled(&self, factor: f32) -> Scene {
        let mut copy = self.clone();
        copy.scale_all(factor);
        copy
    }

    /// Returns a clone scaled independently on x and y.
    pub fn scaled_xy(&self, sx: f32, sy: f32) -> Scene {
        let mut copy = self.clone();
        copy.scale_all_xy(sx, sy);
        copy
    }

    /// Scale this scene in place (no clone). Prefer this over `scaled()`
    /// at call sites that own the scene and discard it after rendering.
    pub fn scale_in_place_xy(&mut self, sx: f32, sy: f32) -> bool {
        self.scale_all_xy(sx, sy)
    }

    /// Traverses the scene and resolves inherited transform, opacity and clip,
    /// returning visible nodes in painter order (stable `z` ordering).
    ///
    /// Invisible nodes and their subtrees are skipped, as are nodes whose
    /// effective opacity is zero or whose clip is empty after intersection.
    pub fn resolve(&self) -> Vec<ResolvedNode<'_>> {
        let mut out = Vec::new();
        let mut ctx = ResolveCtx {
            scene: self,
            out: &mut out,
        };
        for &root in &self.roots {
            ctx.visit(root, Affine2D::IDENTITY, 1.0, None, 0.0, 0);
        }
        out
    }

    /// Resolves the scene and returns nodes sorted globally by `(z, traversal
    /// order)`? Painter order is hierarchical, so this is only a helper to
    /// inspect the resolved list; the returned slice is the same as
    /// [`Scene::resolve`].
    pub fn visible_count(&self) -> usize {
        self.resolve().len()
    }
}

struct ResolveCtx<'a, 'b> {
    scene: &'a Scene,
    out: &'b mut Vec<ResolvedNode<'a>>,
}

impl<'a> ResolveCtx<'a, '_> {
    fn visit(
        &mut self,
        id: NodeId,
        parent_transform: Affine2D,
        parent_opacity: f32,
        parent_clip: Option<RectF>,
        parent_clip_radius: f32,
        depth: usize,
    ) {
        let Some(node) = self.scene.node(id) else {
            return;
        };
        if !node.visible {
            return;
        }
        let local_opacity = node.opacity.clamp(0.0, 1.0);
        let opacity = parent_opacity * local_opacity;
        if opacity <= 0.0 {
            return;
        }
        let world = parent_transform.then(node.transform.to_affine());

        // Local clip is transformed to a world-space AABB and intersected
        // with the inherited clip. A rounded local clip also carries a
        // world-space radius derived from the transform's average scale.
        let local_radius = self.scene.clip_radius(id);
        let local_clip = node.clip.map(|c| {
            let effective_radius = local_radius
                .max(0.0)
                .min(c.width.abs() * 0.5)
                .min(c.height.abs() * 0.5);
            (
                effective_radius,
                world.transform_rect(c.x, c.y, c.width.max(0.0), c.height.max(0.0)),
            )
        });
        let local_clip_world = local_clip.map(|(_, rect)| rect);
        let clip = match (parent_clip, local_clip_world) {
            (Some(a), Some(b)) => {
                let inter = a.intersect(&b);
                if inter.is_empty() {
                    return;
                }
                Some(inter)
            }
            (Some(a), None) => {
                let _ = a;
                Some(a)
            }
            (None, Some(b)) => {
                if b.is_empty() {
                    return;
                }
                Some(b)
            }
            (None, None) => None,
        };
        let own_rounded_clip = local_clip.is_some_and(|(r, _)| r > 0.0);
        let clip_radius = if let Some((r, _)) = local_clip {
            let sx = (world.m00 * world.m00 + world.m10 * world.m10).sqrt();
            let sy = (world.m01 * world.m01 + world.m11 * world.m11).sqrt();
            let scale = ((sx + sy) * 0.5).max(0.0);
            r * scale
        } else {
            parent_clip_radius
        };

        self.out.push(ResolvedNode {
            id,
            kind: &node.kind,
            size: node.size,
            transform: world,
            opacity,
            local_opacity,
            clip,
            clip_radius,
            own_rounded_clip,
            z: node.z,
            depth,
            effect: node.effect.as_ref(),
            mask: node.mask.as_deref(),
            effect_params: node.effect_params.as_deref(),
            capture: node.capture.as_deref(),
            shader_textures: &node.shader_textures,
        });

        if node.children.is_empty() {
            return;
        }
        // Stable sort by z (equal z keeps insertion order).
        let mut children: Vec<NodeId> = node.children.clone();
        children.sort_by_key(|cid| self.scene.node(*cid).map(|n| n.z).unwrap_or(i32::MAX));
        for cid in children {
            self.visit(cid, world, opacity, clip, clip_radius, depth + 1);
        }
    }
}

/// A node after inheritance resolution, borrowed from its [`Scene`].
#[derive(Clone, Debug)]
pub struct ResolvedNode<'a> {
    pub id: NodeId,
    pub kind: &'a NodeKind,
    pub size: [f32; 2],
    /// World transform (parent transforms composed with this node's).
    pub transform: Affine2D,
    /// Effective opacity (ancestors multiplied).
    pub opacity: f32,
    /// Local opacity of this node only (before ancestor multiplication).
    pub local_opacity: f32,
    /// Effective clip rectangle in world pixels (ancestor clips intersected).
    pub clip: Option<RectF>,
    /// World-space corner radius for the effective clip (`0` = rectangular).
    pub clip_radius: f32,
    /// True when this node itself declares a rounded clip.
    pub own_rounded_clip: bool,
    pub z: i32,
    /// Depth in the scene tree (roots are 0).
    pub depth: usize,
    /// Offscreen effect attached to this node, if any.
    pub effect: Option<&'a Effect>,
    /// Offscreen alpha mask attached to this node, if any.
    pub mask: Option<&'a MaskDef>,
    /// Advanced effect parameters attached to this node, if any.
    pub effect_params: Option<&'a EffectParams>,
    /// Offscreen source capture attached to this node, if any.
    pub capture: Option<&'a CaptureDef>,
    /// Sampler2D texture inputs for a shader node.
    pub shader_textures: &'a [ShaderTextureBinding],
}

impl ResolvedNode<'_> {
    /// World-space axis-aligned bounds of the node's `size` rectangle.
    pub fn world_bounds(&self) -> RectF {
        self.transform
            .transform_rect(0.0, 0.0, self.size[0], self.size[1])
    }
}

/// Packs an affine transform into the flat 6-float layout used by shaders and
/// tests: `[m00, m01, m10, m11, tx, ty]`.
pub fn affine_to_flat(a: Affine2D) -> [f32; 6] {
    [a.m00, a.m01, a.m10, a.m11, a.tx, a.ty]
}

/// Small helper used by renderers to find nodes by kind.
pub fn collect_missing_image_sources(scene: &Scene) -> Vec<String> {
    let mut seen: HashMap<String, ()> = HashMap::new();
    let mut missing = Vec::new();
    for r in scene.resolve() {
        if let NodeKind::Image { source, .. } = r.kind {
            let key = source.cache_key();
            if seen.insert(key.clone(), ()).is_none() {
                match source {
                    ImageSource::Path(p) if !p.exists() => missing.push(key),
                    _ => {}
                }
            }
        }
    }
    missing
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::Color;

    fn rect(color: Color) -> NodeKind {
        NodeKind::Rect {
            color,
            radius: 0.0,
            border: None,
            gradient: None,
        }
    }

    #[test]
    fn push_node_tracks_parent_and_children() {
        let mut scene = Scene::new();
        let root = scene.push_group(None);
        let child = scene.push_node(Some(root), rect(Color::WHITE));
        assert_eq!(scene.len(), 2);
        assert_eq!(scene.children(root), &[child]);
        assert_eq!(scene.node(child).unwrap().parent, Some(root));
        assert_eq!(scene.roots(), &[root]);
    }

    #[test]
    fn remove_subtree_and_stale_ids() {
        let mut scene = Scene::new();
        let root = scene.push_group(None);
        let child = scene.push_group(Some(root));
        let grandchild = scene.push_node(Some(child), rect(Color::WHITE));
        let sibling = scene.push_node(Some(root), rect(Color::BLACK));
        assert!(scene.remove(child));
        assert!(!scene.remove(child));
        assert_eq!(scene.len(), 2);
        assert!(scene.node(child).is_none());
        assert!(scene.node(grandchild).is_none());
        assert_eq!(scene.children(root), &[sibling]);
        assert!(!scene.set_opacity(grandchild, 0.5));
        // Freed slots are reused with a new generation; old handles stay dead.
        let reused = scene.push_node(Some(root), rect(Color::WHITE));
        assert_ne!(reused, grandchild);
        assert!(scene.node(grandchild).is_none());
        assert!(scene.node(reused).is_some());
    }

    #[test]
    fn setters_update_fields() {
        let mut scene = Scene::new();
        let n = scene.push_node(None, rect(Color::BLACK));
        assert!(scene.set_size(n, 100.0, 50.0));
        assert!(scene.set_color(n, Color::WHITE));
        assert!(scene.set_radius(n, 8.0));
        assert!(scene.set_border(n, Some(Border::new(2.0, Color::WHITE))));
        assert!(scene.set_clip(n, Some(ClipRect::new(1.0, 2.0, 3.0, 4.0))));
        assert!(scene.set_opacity(n, 2.0));
        assert!(scene.set_z(n, 7));
        assert!(!scene.set_text(n, "nope"));
        let node = scene.node(n).unwrap();
        assert_eq!(node.size, [100.0, 50.0]);
        assert_eq!(node.opacity, 1.0);
        assert_eq!(node.z, 7);
        assert_eq!(node.clip.unwrap().width, 3.0);
        match &node.kind {
            NodeKind::Rect { color, radius, .. } => {
                assert_eq!(*color, Color::WHITE);
                assert_eq!(*radius, 8.0);
            }
            _ => panic!("wrong kind"),
        }
    }

    #[test]
    fn traversal_inherits_transform_opacity_and_clip() {
        let mut scene = Scene::new();
        let root = scene.push_group(None);
        let child = scene.push_group(Some(root));
        let leaf = scene.push_node(Some(child), rect(Color::WHITE));
        scene.set_translation(root, 10.0, 20.0);
        scene.set_scale(root, 2.0, 2.0);
        scene.set_opacity(root, 0.5);
        scene.set_opacity(child, 0.5);
        scene.set_clip(root, Some(ClipRect::new(0.0, 0.0, 50.0, 50.0)));
        scene.set_translation(child, 5.0, 5.0);
        scene.set_size(leaf, 10.0, 10.0);
        scene.set_opacity(leaf, 0.8);
        let resolved = scene.resolve();
        assert_eq!(resolved.len(), 3);
        let leaf_r = resolved.iter().find(|r| r.id == leaf).unwrap();
        // root: scale 2, translate (10,20); child translate (5,5) is scaled by 2.
        let origin = leaf_r.transform.transform_point([0.0, 0.0]);
        assert!((origin[0] - 20.0).abs() < 1e-4);
        assert!((origin[1] - 30.0).abs() < 1e-4);
        assert!((leaf_r.opacity - 0.2).abs() < 1e-5);
        let clip = leaf_r.clip.unwrap();
        assert!((clip.width - 100.0).abs() < 1e-4);
        assert!((clip.height - 100.0).abs() < 1e-4);
        // World bounds: leaf local 10x10 scaled by 2 => 20x20 at (20,30).
        let b = leaf_r.world_bounds();
        assert!((b.x - 20.0).abs() < 1e-4);
        assert!((b.width - 20.0).abs() < 1e-4);
    }

    #[test]
    fn rotation_and_clip_intersection() {
        let mut scene = Scene::new();
        let root = scene.push_group(None);
        let child = scene.push_node(Some(root), rect(Color::WHITE));
        scene.set_size(root, 100.0, 100.0);
        scene.set_size(child, 50.0, 50.0);
        scene.set_clip(root, Some(ClipRect::new(0.0, 0.0, 40.0, 100.0)));
        scene.set_clip(child, Some(ClipRect::new(10.0, 0.0, 100.0, 30.0)));
        let resolved = scene.resolve();
        let cr = resolved.iter().find(|r| r.id == child).unwrap();
        let clip = cr.clip.unwrap();
        assert!((clip.x - 10.0).abs() < 1e-4);
        assert!((clip.width - 30.0).abs() < 1e-4);
        assert!((clip.height - 30.0).abs() < 1e-4);

        // Rotation by 90 degrees transforms local clip into world AABB.
        scene.set_rotation(child, std::f32::consts::FRAC_PI_2);
        scene.set_clip(child, None);
        let resolved = scene.resolve();
        let cr = resolved.iter().find(|r| r.id == child).unwrap();
        let b = cr.world_bounds();
        assert!((b.width - 50.0).abs() < 1e-3);
        assert!((b.height - 50.0).abs() < 1e-3);
    }

    #[test]
    fn invisible_and_zero_opacity_prune_subtrees() {
        let mut scene = Scene::new();
        let hidden = scene.push_group(None);
        let child = scene.push_node(Some(hidden), rect(Color::WHITE));
        scene.set_visible(hidden, false);
        assert!(scene.resolve().is_empty());
        scene.set_visible(hidden, true);
        assert_eq!(scene.resolve().len(), 2);
        scene.set_opacity(hidden, 0.0);
        assert!(scene.resolve().is_empty());
        scene.set_opacity(child, 0.5);
        assert!(scene.resolve().is_empty());
    }

    #[test]
    fn z_order_is_stable() {
        let mut scene = Scene::new();
        let root = scene.push_group(None);
        let a = scene.push_node(Some(root), rect(Color::from_rgba8(1, 0, 0, 255)));
        let b = scene.push_node(Some(root), rect(Color::from_rgba8(2, 0, 0, 255)));
        let c = scene.push_node(Some(root), rect(Color::from_rgba8(3, 0, 0, 255)));
        scene.set_z(b, 5);
        scene.set_z(c, -1);
        let order: Vec<NodeId> = scene.resolve().into_iter().map(|r| r.id).collect();
        assert_eq!(order, vec![root, c, a, b]);
        // Equal z keeps insertion order.
        scene.set_z(b, 0);
        let order: Vec<NodeId> = scene.resolve().into_iter().map(|r| r.id).collect();
        assert_eq!(order, vec![root, c, a, b]);
    }

    #[test]
    fn hierarchical_order_keeps_children_above_parent_siblings() {
        let mut scene = Scene::new();
        let root = scene.push_group(None);
        let child = scene.push_group(Some(root));
        let grandchild = scene.push_node(Some(child), rect(Color::WHITE));
        let sibling = scene.push_node(Some(root), rect(Color::BLACK));
        scene.set_z(child, 10);
        scene.set_z(sibling, 5);
        let order: Vec<NodeId> = scene.resolve().into_iter().map(|r| r.id).collect();
        assert_eq!(order, vec![root, sibling, child, grandchild]);
    }

    #[test]
    fn transform_matrix_composition() {
        let t = Transform::identity()
            .translation(10.0, 0.0)
            .scale(2.0, 2.0)
            .rotation(std::f32::consts::FRAC_PI_2);
        let a = t.to_affine();
        // Scale (1,0)->(2,0), rotate 90 => (0,2), translate => (10,2).
        let p = a.transform_point([1.0, 0.0]);
        assert!((p[0] - 10.0).abs() < 1e-4);
        assert!((p[1] - 2.0).abs() < 1e-4);
        let composed = Affine2D::translation(5.0, 5.0).then(a);
        let q = composed.transform_point([1.0, 0.0]);
        assert!((q[0] - 15.0).abs() < 1e-4);
        assert!((q[1] - 7.0).abs() < 1e-4);
    }

    #[test]
    fn effect_shape_and_video_setters() {
        use crate::image::ImageData;
        use crate::shape::ShapePath;
        let mut scene = Scene::new();
        let shape = scene.push_node(
            None,
            NodeKind::Shape {
                paths: vec![ShapePath::new([0.0, 0.0])],
            },
        );
        assert!(scene.set_shape_paths(shape, vec![ShapePath::new([1.0, 1.0]).line_to([5.0, 5.0])]));
        match &scene.node(shape).unwrap().kind {
            NodeKind::Shape { paths } => assert_eq!(paths.len(), 1),
            _ => panic!("wrong kind"),
        }
        let effect = Effect {
            blur_enabled: true,
            blur: 0.5,
            ..Default::default()
        };
        assert!(scene.set_effect(shape, Some(effect)));
        let resolved = scene.resolve();
        assert_eq!(resolved[0].effect, Some(&effect));
        assert!(resolved[0].effect.unwrap().blur_radius_px() > 0.0);

        let video = scene.push_node(
            None,
            NodeKind::Video {
                key: "v".into(),
                frame: None,
                sequence: 0,
                fit: ImageFit::Fill,
            },
        );
        let frame = ImageData {
            width: 1,
            height: 1,
            rgba: Arc::from(vec![1, 2, 3, 255].into_boxed_slice()),
        };
        assert!(scene.set_video_frame(video, Some(frame.clone()), 3));
        match &scene.node(video).unwrap().kind {
            NodeKind::Video {
                frame: Some(f),
                sequence,
                ..
            } => {
                assert_eq!(*f, frame);
                assert_eq!(*sequence, 3);
            }
            _ => panic!("wrong kind"),
        }
    }

    #[test]
    fn rounded_clip_radius_and_scene_scaling() {
        let mut scene = Scene::new();
        let root = scene.push_group(None);
        scene.set_scale(root, 2.0, 2.0);
        assert!(scene.set_rounded_clip(root, Some(ClipRect::full(10.0, 10.0)), 4.0));
        let child = scene.push_node(Some(root), rect(Color::WHITE));
        scene.set_size(child, 10.0, 10.0);
        let resolved = scene.resolve();
        let root_r = resolved.iter().find(|r| r.id == root).unwrap();
        assert!(root_r.own_rounded_clip);
        assert!((root_r.clip_radius - 8.0).abs() < 1e-4);
        assert!((root_r.clip.unwrap().width - 20.0).abs() < 1e-4);
        let child_r = resolved.iter().find(|r| r.id == child).unwrap();
        assert!(!child_r.own_rounded_clip);
        assert!((child_r.clip_radius - 8.0).abs() < 1e-4);

        // Scaling the whole scene composes with the root transform.
        let scaled = scene.scaled(1.5);
        let scaled_resolved = scaled.resolve();
        let child_scaled = scaled_resolved.iter().find(|r| r.id == child).unwrap();
        let b = child_scaled.world_bounds();
        assert!((b.width - 30.0).abs() < 1e-4, "{b:?}");
        assert!((child_scaled.clip_radius - 12.0).abs() < 1e-4);
        assert!(scene.scale_all(0.0) == false);
    }

    #[test]
    fn image_source_cache_keys() {
        let p = ImageSource::from_path("/tmp/a.png");
        assert_eq!(p.cache_key(), "path:/tmp/a.png");
        let b = ImageSource::from_bytes("icon", vec![1, 2, 3]);
        assert_eq!(b.cache_key(), "bytes:icon");
        assert_eq!(b, ImageSource::from_bytes("icon", vec![1, 2, 3]));
    }
}
