// SPDX-License-Identifier: AGPL-3.0-only
//! Bridge from `qml-runtime` objects to a `kani-render::Scene`.
//!
//! This is deliberately one-way and property driven: the runtime remains the
//! source of truth for bindings, animations and layout, while the bridge
//! snapshots the current visual tree into the backend-independent scene graph.
//! Calling `sync()` after a `flush()` or `tick()` therefore mirrors animated
//! properties into the renderer without any Qt/QML threading model.
//!
//! Besides the full-document snapshot, the bridge can snapshot a specific
//! QML object subtree or a single Quickshell window (`PanelWindow`,
//! `FloatingWindow`, `PopupWindow`) into its own isolated scene. Window
//! scenes render the window's visual children, skip nested window objects and
//! use the window `color` as an optional background rectangle.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use kani_render::{
    BlurMode, Border, CaptureDef, ClipRect, Color, Effect, EffectParams, GlslUniform,
    GlslUniformKind, Gradient, GradientStop, HorizontalAlignment, ImageData, ImageFit, ImageSource,
    LineCap, LineJoin, MaskDef, NodeId, NodeKind, PathCommand, RectF, Scene, ShaderTextureBinding,
    ShaderTextureSource, ShapePath, Stroke, TextElideMode, TextStyle, TextWrapMode,
    VerticalAlignment, looks_like_glsl, translate_glsl_fragment, validate_user_shader,
};
use qml_runtime::{BuiltinKind, Engine, LoadError, ObjectId, QmlValue};
use qml_syntax::PropertyKind;
use std::sync::{Mutex, OnceLock};

use crate::preprocess::rewrite_qml_enums;
use crate::visual::new_visual_engine;

/// A QML document loaded into the pure-Rust engine and mirrored into a scene.
pub struct QmlDocument {
    engine: Engine,
    root: ObjectId,
    base_dir: Option<PathBuf>,
    scene: Scene,
    diagnostics: Vec<String>,
    /// Host-injected RGBA frames keyed by QML video/animated source string.
    video_frames: HashMap<String, (ImageData, u64)>,
}

impl QmlDocument {
    /// Create an empty document backed by a lenient engine with visual types.
    pub fn new() -> Self {
        let engine = new_visual_engine();
        let mut document = Self {
            engine,
            root: ObjectId(0),
            base_dir: None,
            scene: Scene::new(),
            diagnostics: Vec::new(),
            video_frames: HashMap::new(),
        };
        document.root = document
            .engine
            .load_str("import QtQuick\nItem {}\n")
            .expect("trivial QML root must load");
        document.sync();
        document
    }

    /// Load QML source text. Known namespace enum constants are rewritten to
    /// numeric values before parsing.
    pub fn load_str(&mut self, source: &str) -> Result<ObjectId, LoadError> {
        let rewritten = rewrite_qml_enums(source);
        let root = self.engine.load_str(&rewritten)?;
        self.root = root;
        self.sync();
        Ok(root)
    }

    /// Load a QML file; relative image sources resolve against its directory.
    pub fn load_file(&mut self, path: impl AsRef<Path>) -> Result<ObjectId, LoadError> {
        let path = path.as_ref();
        let parent = path.parent().map(Path::to_path_buf);
        self.base_dir = parent.clone();
        let root = match std::fs::read_to_string(path) {
            Ok(source) => {
                if let Some(dir) = &parent {
                    self.engine.set_shell_root(dir);
                }
                let rewritten = rewrite_qml_enums(&source);
                self.engine.load_str(&rewritten)?
            }
            Err(_) => self.engine.load_file(path)?,
        };
        self.root = root;
        self.sync();
        Ok(root)
    }

    /// Base directory used to resolve relative image sources in `load_str`.
    pub fn set_base_dir(&mut self, dir: impl Into<PathBuf>) {
        self.base_dir = Some(dir.into());
        if let Some(dir) = &self.base_dir {
            self.engine.set_shell_root(dir);
        }
    }

    pub fn base_dir(&self) -> Option<&Path> {
        self.base_dir.as_deref()
    }

    pub fn root(&self) -> ObjectId {
        self.root
    }

    pub fn engine(&self) -> &Engine {
        &self.engine
    }

    pub fn engine_mut(&mut self) -> &mut Engine {
        &mut self.engine
    }

    pub fn scene(&self) -> &Scene {
        &self.scene
    }

    /// Snapshot a specific QML object subtree into a standalone [`Scene`],
    /// excluding nested window objects (`PanelWindow`, `FloatingWindow`,
    /// `PopupWindow`). When `object` is itself a window this behaves like
    /// [`QmlDocument::scene_for_window`].
    pub fn scene_for_object(&mut self, object: ObjectId) -> Scene {
        if self.engine.type_name(object).is_some_and(is_window_type) {
            return self.scene_for_window(object);
        }
        let mut builder = SceneBuilder::new(
            &self.engine,
            self.base_dir.as_deref(),
            &self.video_frames,
            true,
        );
        if self.engine.object(object).is_some() {
            builder.push_object(None, object, 0);
        }
        self.diagnostics = builder.diagnostics;
        builder.scene
    }

    /// Snapshot one shell window into a standalone [`Scene`] sized from the
    /// window's own `width`/`implicitWidth` and `height`/`implicitHeight`.
    pub fn scene_for_window(&mut self, window: ObjectId) -> Scene {
        let mut builder = SceneBuilder::new(
            &self.engine,
            self.base_dir.as_deref(),
            &self.video_frames,
            true,
        );
        builder.build_window(window, None, None);
        self.diagnostics = builder.diagnostics;
        builder.scene
    }

    /// Snapshot one shell window at an explicit logical size (used by the
    /// multi-window host after the compositor resolves the surface size).
    pub fn scene_for_window_sized(&mut self, window: ObjectId, width: f32, height: f32) -> Scene {
        let mut builder = SceneBuilder::new(
            &self.engine,
            self.base_dir.as_deref(),
            &self.video_frames,
            true,
        );
        builder.build_window(window, Some(width), Some(height));
        self.diagnostics = builder.diagnostics;
        builder.scene
    }

    /// Feeds or replaces the RGBA frame for a video/animated source key and
    /// re-syncs the scene. `sequence` changes trigger a texture upload in the
    /// renderer; repeating the same sequence reuses the cached texture.
    pub fn set_video_frame(&mut self, key: impl Into<String>, frame: ImageData, sequence: u64) {
        self.video_frames.insert(key.into(), (frame, sequence));
        self.sync();
    }

    /// Removes a host-injected video frame and re-syncs the scene.
    pub fn remove_video_frame(&mut self, key: &str) {
        self.video_frames.remove(key);
        self.sync();
    }

    /// Runtime diagnostics plus bridge-level warnings (bad colors, missing
    /// image paths, unsupported values).
    pub fn diagnostics(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .engine
            .diagnostics()
            .iter()
            .map(|d| format!("{}: {}", d.severity, d.message))
            .collect();
        out.extend(self.diagnostics.iter().cloned());
        out
    }

    /// Advance timers, animations and pending signals by `dt_ms` and refresh
    /// the scene.
    pub fn tick(&mut self, dt_ms: f64) {
        self.engine.tick(dt_ms);
        self.sync();
    }

    /// Settle bindings and refresh the scene.
    pub fn flush(&mut self) {
        self.engine.flush();
        self.sync();
    }

    /// Rebuild the full-document scene snapshot from the current QML tree.
    pub fn sync(&mut self) {
        let mut builder = SceneBuilder::new(
            &self.engine,
            self.base_dir.as_deref(),
            &self.video_frames,
            false,
        );
        if let Some(root) = self.engine.root() {
            builder.push_object(None, root, 0);
        }
        self.scene = builder.scene;
        self.diagnostics = builder.diagnostics;
    }
}

/// Snapshot a QML object subtree from an arbitrary engine (for example a
/// `kani-runtime::Runtime` engine) into a standalone scene.
pub fn build_object_scene(
    engine: &Engine,
    object: ObjectId,
    base_dir: Option<&Path>,
) -> (Scene, Vec<String>) {
    if engine.type_name(object).is_some_and(is_window_type) {
        return build_window_scene(engine, object, None, None, base_dir);
    }
    let frames = HashMap::new();
    let mut builder = SceneBuilder::new(engine, base_dir, &frames, true);
    if engine.object(object).is_some() {
        builder.push_object(None, object, 0);
    }
    (builder.scene, builder.diagnostics)
}

/// Monotonic-ish revision of all live media frame slots currently reachable
/// from QML objects. Hosts can compare this between ticks to detect video
/// frame updates that happened without a normal visual property change.
///
/// Reads the engine's incrementally maintained slot index instead of
/// scanning (and allocating) every object id on every call.
pub fn video_frame_revision(engine: &Engine) -> u64 {
    let mut revision = 0u64;
    for (_object, slot) in engine.video_frame_objects() {
        if let Some(frame) = kani_runtime::state::live_frame(slot) {
            revision = revision
                .wrapping_add(frame.sequence)
                .wrapping_add((frame.sequence.rotate_left(17)) ^ slot);
        }
    }
    revision
}

/// Per-slot last-seen sequences, so [`video_objects_with_changed_frames`]
/// can attribute a revision change to the exact objects that advanced.
fn last_seen_slot_sequences() -> &'static Mutex<HashMap<u64, u64>> {
    static MAP: OnceLock<Mutex<HashMap<u64, u64>>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Objects whose live video slot published a new sequence since the last
/// call. Updates the remembered sequences. Comparatively the frame
/// registry is only consulted for indexed slots (a handful), not every
/// QML object in the shell.
pub fn video_objects_with_changed_frames(engine: &Engine) -> Vec<ObjectId> {
    let mut changed = Vec::new();
    let mut seen = match last_seen_slot_sequences().lock() {
        Ok(guard) => guard,
        Err(_) => return changed,
    };
    let objects = engine.video_frame_objects();
    // Prune slots that no longer exist (destruction/reload).
    let live_slots: HashSet<u64> = objects.iter().map(|(_, slot)| *slot).collect();
    seen.retain(|slot, _| live_slots.contains(slot));
    for (object, slot) in objects {
        let sequence = kani_runtime::state::live_frame(slot).map(|frame| frame.sequence);
        match sequence {
            Some(sequence) => {
                let previous = seen.insert(slot, sequence);
                if previous != Some(sequence) {
                    changed.push(object);
                }
            }
            None => {
                seen.remove(&slot);
            }
        }
    }
    changed
}

/// Snapshot one Quickshell window from an arbitrary engine into a standalone
/// scene. `width`/`height` override the window properties when positive/Some.
pub fn build_window_scene(
    engine: &Engine,
    window: ObjectId,
    width: Option<f32>,
    height: Option<f32>,
    base_dir: Option<&Path>,
) -> (Scene, Vec<String>) {
    let frames = HashMap::new();
    let mut builder = SceneBuilder::new(engine, base_dir, &frames, true);
    builder.build_window(window, width, height);
    (builder.scene, builder.diagnostics)
}

/// Representation shared by the bridge and host layers to identify QML
/// objects that are shell windows rather than visual items.
pub fn is_window_type(type_name: &str) -> bool {
    matches!(
        type_name,
        "PanelWindow" | "FloatingWindow" | "PopupWindow" | "ProxyWindowBase"
    )
}

fn frozen_capture_cache() -> &'static Mutex<HashMap<(usize, u64), (u64, Scene, [u32; 2])>> {
    static CACHE: OnceLock<Mutex<HashMap<(usize, u64), (u64, Scene, [u32; 2])>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

struct SceneBuilder<'a> {
    engine: &'a Engine,
    base_dir: Option<&'a Path>,
    video_frames: &'a HashMap<String, (ImageData, u64)>,
    scene: Scene,
    diagnostics: Vec<String>,
    layer_groups: HashMap<ObjectId, ObjectId>,
    effect_stack: Vec<ObjectId>,
    exclude_windows: bool,
    /// Objects referenced as hidden `ShaderEffectSource.sourceItem`.
    hidden_sources: HashSet<ObjectId>,
    /// Allows pushing one of `hidden_sources` while cloning it under its
    /// ShaderEffectSource wrapper.
    allow_hidden: bool,
    /// Sampler textures discovered while reading the current ShaderEffect.
    pending_shader_textures: Vec<ShaderTextureBinding>,
}

impl<'a> SceneBuilder<'a> {
    fn new(
        engine: &'a Engine,
        base_dir: Option<&'a Path>,
        video_frames: &'a HashMap<String, (ImageData, u64)>,
        exclude_windows: bool,
    ) -> Self {
        let mut layer_groups = HashMap::new();
        let mut hidden_sources = HashSet::new();
        for id in engine.object_ids() {
            if let Some(obj) = engine.object(id) {
                if obj.type_name == "layer" {
                    if let Some(parent) = obj.parent {
                        layer_groups.insert(parent, id);
                    }
                }
                if obj.type_name == "ShaderEffectSource" {
                    let hide = matches!(
                        engine.get_property(id, "hideSource"),
                        Ok(QmlValue::Bool(true))
                    );
                    if hide {
                        if let Ok(QmlValue::Object(source)) = engine.get_property(id, "sourceItem")
                        {
                            if source != id {
                                hidden_sources.insert(source);
                            }
                        }
                    }
                }
            }
        }
        Self {
            engine,
            base_dir,
            video_frames,
            scene: Scene::new(),
            diagnostics: Vec::new(),
            layer_groups,
            effect_stack: Vec::new(),
            exclude_windows,
            hidden_sources,
            allow_hidden: false,
            pending_shader_textures: Vec::new(),
        }
    }

    fn build_window(&mut self, window: ObjectId, width: Option<f32>, height: Option<f32>) {
        if self.engine.object(window).is_none() {
            return;
        }
        let explicit_w = self.read_number(window, "width", 0.0).max(0.0) as f32;
        let implicit_w = self.read_number(window, "implicitWidth", 0.0).max(0.0) as f32;
        let explicit_h = self.read_number(window, "height", 0.0).max(0.0) as f32;
        let implicit_h = self.read_number(window, "implicitHeight", 0.0).max(0.0) as f32;
        let w = width
            .filter(|value| *value > 0.0)
            .unwrap_or(if explicit_w > 0.0 {
                explicit_w
            } else {
                implicit_w
            });
        let h = height
            .filter(|value| *value > 0.0)
            .unwrap_or(if explicit_h > 0.0 {
                explicit_h
            } else {
                implicit_h
            });
        let color = self.read_color(window, "color", Color::TRANSPARENT);
        let mut parent = None;
        if color.a > 0.0 && w > 0.0 && h > 0.0 {
            let node = self.scene.push_node(
                None,
                NodeKind::Rect {
                    color,
                    radius: 0.0,
                    border: None,
                    gradient: None,
                },
            );
            self.scene.set_size(node, w, h);
            parent = Some(node);
        }
        let children: Vec<ObjectId> = self.engine.children(window).to_vec();
        for child in children {
            self.push_object(parent, child, 1);
        }
    }

    fn push_object(
        &mut self,
        parent: Option<NodeId>,
        object: ObjectId,
        depth: usize,
    ) -> Option<NodeId> {
        if depth > 256 {
            self.diagnostics.push(format!(
                "scene bridge depth limit reached at object {object}"
            ));
            return None;
        }
        let (type_name, builtin) = {
            let obj = self.engine.object(object)?;
            if obj.destroyed {
                return None;
            }
            (obj.type_name.clone(), obj.builtin)
        };
        if self.exclude_windows && depth > 0 && is_window_type(&type_name) {
            return None;
        }
        if matches!(
            builtin,
            BuiltinKind::Timer
                | BuiltinKind::Connections
                | BuiltinKind::Component
                | BuiltinKind::Binding
                | BuiltinKind::Animation
                | BuiltinKind::Behavior
                | BuiltinKind::AnimationGroup
                | BuiltinKind::ListElement
                | BuiltinKind::Anchors
                | BuiltinKind::ListModel
        ) {
            return None;
        }
        if self.hidden_sources.contains(&object) && !self.allow_hidden {
            return None;
        }
        if is_gfx_effect_type(&type_name) {
            return Some(self.push_gfx_effect(parent, object, &type_name, depth));
        }
        if is_non_visual_type(&type_name) {
            return None;
        }
        if type_name == "Canvas" {
            return Some(self.push_canvas(parent, object, depth));
        }
        if type_name == "MultiEffect" {
            return Some(self.push_multi_effect(parent, object, depth));
        }
        if type_name == "ShaderEffectSource" {
            return Some(self.push_shader_effect_source(parent, object, depth));
        }
        if matches!(type_name.as_str(), "Flickable" | "ListView" | "GridView") {
            return Some(self.push_view(parent, object, &type_name, depth));
        }
        if matches!(
            type_name.as_str(),
            "ClippingRectangle" | "ClippingWrapperRectangle" | "ClippingWrapperRectangleInternal"
        ) {
            return Some(self.push_clipping_widget(parent, object, &type_name, depth));
        }
        if type_name == "WrapperRectangle" {
            return Some(self.push_wrapper_rectangle(parent, object, depth));
        }
        if type_name == "IconImage" {
            return Some(self.push_icon_image(parent, object));
        }
        if type_name == "IconLabel" {
            return Some(self.push_icon_label(parent, object));
        }
        if is_control_visual_type(&type_name) {
            return Some(self.push_control(parent, object, &type_name, depth));
        }

        self.pending_shader_textures.clear();
        let kind = self.node_kind(object, &type_name, depth);
        let textures = std::mem::take(&mut self.pending_shader_textures);
        let node = self.scene.push_node(parent, kind);
        self.apply_common(node, object);
        if !textures.is_empty() {
            self.scene.set_shader_textures(node, textures);
        }
        if let Some((effect, params)) = self.read_layer_effect(object) {
            self.scene.set_effect(node, Some(effect));
            self.scene.set_effect_params(node, Some(params));
            if let Some(mask) = self.read_mask_def(object) {
                self.scene.set_mask(node, Some(mask));
            }
        }

        let children: Vec<ObjectId> = self.engine.children(object).to_vec();
        let texture_children: HashSet<ObjectId> = if type_name == "ShaderEffect" {
            let mut set = HashSet::new();
            if let Some(obj) = self.engine.object(object) {
                let names: Vec<String> = obj.properties.iter().map(|p| p.name.clone()).collect();
                for name in names {
                    if let Ok(QmlValue::Object(id)) = self.engine.get_property(object, &name) {
                        set.insert(id);
                    }
                }
            }
            set
        } else {
            HashSet::new()
        };
        for child in children {
            if texture_children.contains(&child) {
                continue;
            }
            self.push_object(Some(node), child, depth + 1);
        }
        Some(node)
    }

    fn push_multi_effect(
        &mut self,
        parent: Option<NodeId>,
        object: ObjectId,
        depth: usize,
    ) -> NodeId {
        let node = self.scene.push_node(parent, NodeKind::Group);
        self.apply_common(node, object);
        let (effect, params) = self.read_effect(object);
        self.scene.set_effect(node, Some(effect));
        self.scene.set_effect_params(node, Some(params));
        if let Some(mask) = self.read_mask_def(object) {
            self.scene.set_mask(node, Some(mask));
        }
        if let Some(source) = self.read_object_property(object, "source") {
            if source != object && !self.effect_stack.contains(&source) {
                let effect_x = self.read_number(object, "x", 0.0) as f32;
                let effect_y = self.read_number(object, "y", 0.0) as f32;
                self.effect_stack.push(source);
                if let Some(clone) = self.push_object(Some(node), source, depth + 1) {
                    let source_x = self.read_number(source, "x", 0.0) as f32;
                    let source_y = self.read_number(source, "y", 0.0) as f32;
                    self.scene
                        .set_translation(clone, source_x - effect_x, source_y - effect_y);
                    self.scene.set_visible(clone, true);
                }
                self.effect_stack.pop();
            }
        }
        let children: Vec<ObjectId> = self.engine.children(object).to_vec();
        for child in children {
            self.push_object(Some(node), child, depth + 1);
        }
        node
    }

    fn live_frame_for(&self, object: ObjectId) -> Option<(ImageData, u64)> {
        let slot = self.read_number(object, "__kaniFrameSlot", 0.0).round() as u64;
        if slot == 0 {
            return None;
        }
        let frame = kani_runtime::state::live_frame(slot)?;
        Some((
            ImageData {
                width: frame.width,
                height: frame.height,
                // Arc-shared: no pixel copy between registry and scene.
                rgba: frame.rgba.clone(),
            },
            frame.sequence,
        ))
    }

    fn read_canvas_size(&self, object: ObjectId) -> Option<(f32, f32)> {
        match self.engine.get_property(object, "canvasSize") {
            Ok(QmlValue::Map(map)) => {
                let w = map.get("width").and_then(QmlValue::as_f64)?;
                let h = map.get("height").and_then(QmlValue::as_f64)?;
                Some((w.max(0.0) as f32, h.max(0.0) as f32))
            }
            Ok(QmlValue::Array(items)) if items.len() >= 2 => {
                let w = items[0].as_f64()?;
                let h = items[1].as_f64()?;
                Some((w.max(0.0) as f32, h.max(0.0) as f32))
            }
            _ => None,
        }
    }

    fn push_canvas(&mut self, parent: Option<NodeId>, object: ObjectId, depth: usize) -> NodeId {
        let width = self.read_number(object, "width", 0.0).max(0.0) as f32;
        let height = self.read_number(object, "height", 0.0).max(0.0) as f32;
        let (canvas_w, canvas_h) = self.read_canvas_size(object).unwrap_or((width, height));
        let node = self.scene.push_node(parent, NodeKind::Group);
        self.apply_common(node, object);
        if canvas_w > 0.0 && canvas_h > 0.0 {
            self.scene
                .set_clip(node, Some(ClipRect::new(0.0, 0.0, canvas_w, canvas_h)));
        }
        self.append_canvas_draws(node, object, canvas_w, canvas_h);
        let children: Vec<ObjectId> = self.engine.children(object).to_vec();
        for child in children {
            let Some(child_type) = self.engine.type_name(child) else {
                continue;
            };
            if matches!(
                child_type,
                "CanvasContext2D" | "CanvasGradient" | "CanvasPattern"
            ) {
                continue;
            }
            self.push_object(Some(node), child, depth + 1);
        }
        node
    }

    fn append_canvas_draws(
        &mut self,
        parent: NodeId,
        object: ObjectId,
        canvas_w: f32,
        canvas_h: f32,
    ) {
        let state = match self.engine.get_property(object, "__canvas") {
            Ok(QmlValue::Map(map)) => map,
            _ => return,
        };
        let display = match state.get("display") {
            Some(QmlValue::Array(items)) => items.clone(),
            _ => return,
        };
        struct Pending {
            cmd: std::collections::BTreeMap<String, QmlValue>,
            clip: Option<RectF>,
            bounds: Option<RectF>,
        }
        let mut pending: Vec<Pending> = Vec::new();
        let mut clip_stack: Vec<Option<RectF>> = Vec::new();
        let mut current_clip: Option<RectF> = None;
        for item in display {
            let QmlValue::Map(cmd) = item else {
                continue;
            };
            let kind = cv_map_str(&cmd, "kind");
            match kind.as_str() {
                "save" => clip_stack.push(current_clip.clone()),
                "restore" => {
                    if let Some(previous) = clip_stack.pop() {
                        current_clip = previous;
                    }
                }
                "clip" => {
                    let path = cv_map_array(&cmd, "path");
                    let m = cv_cmd_transform(&cmd);
                    let bounds = cv_path_bounds(&path, m);
                    current_clip = Some(match bounds {
                        Some(b) => match current_clip {
                            Some(existing) => existing.intersect(&b),
                            None => b,
                        },
                        None => RectF {
                            x: 0.0,
                            y: 0.0,
                            width: 0.0,
                            height: 0.0,
                        },
                    });
                }
                "clearRect" => {
                    let x = cv_map_num(&cmd, "x", 0.0) as f32;
                    let y = cv_map_num(&cmd, "y", 0.0) as f32;
                    let w = cv_map_num(&cmd, "w", 0.0) as f32;
                    let h = cv_map_num(&cmd, "h", 0.0) as f32;
                    let m = cv_cmd_transform(&cmd);
                    let rect = cv_transform_rect_bounds(m, x, y, w, h);
                    let identity = cv_is_identity(m);
                    let full = identity
                        && x.min(x + w) <= 0.01
                        && y.min(y + h) <= 0.01
                        && x.max(x + w) >= canvas_w - 0.01
                        && y.max(y + h) >= canvas_h - 0.01;
                    if full {
                        pending.clear();
                    } else {
                        pending.retain(|p| match p.bounds {
                            Some(b) => {
                                !(b.x >= rect.x - 0.01
                                    && b.y >= rect.y - 0.01
                                    && b.right() <= rect.right() + 0.01
                                    && b.bottom() <= rect.bottom() + 0.01)
                            }
                            None => true,
                        });
                    }
                }
                _ => {
                    let bounds = cv_command_bounds(&cmd, canvas_w, canvas_h);
                    pending.push(Pending {
                        cmd: cmd.clone(),
                        clip: current_clip.clone(),
                        bounds,
                    });
                }
            }
        }
        for entry in pending {
            self.emit_canvas_draw(parent, &entry.cmd, entry.clip, canvas_w, canvas_h);
        }
    }

    fn canvas_clip_parent(
        &mut self,
        parent: NodeId,
        clip: Option<RectF>,
        canvas_w: f32,
        canvas_h: f32,
    ) -> NodeId {
        let Some(clip) = clip else {
            return parent;
        };
        if clip.width <= 0.0 || clip.height <= 0.0 {
            let node = self.scene.push_node(Some(parent), NodeKind::Group);
            self.scene
                .set_clip(node, Some(ClipRect::new(0.0, 0.0, 0.0, 0.0)));
            return node;
        }
        if clip.x <= 0.01
            && clip.y <= 0.01
            && clip.right() >= canvas_w - 0.01
            && clip.bottom() >= canvas_h - 0.01
        {
            return parent;
        }
        let group = self.scene.push_node(Some(parent), NodeKind::Group);
        self.scene
            .set_size(group, canvas_w.max(0.0), canvas_h.max(0.0));
        self.scene.set_clip(
            group,
            Some(ClipRect::new(clip.x, clip.y, clip.width, clip.height)),
        );
        group
    }

    fn apply_canvas_shadow(
        &mut self,
        node: NodeId,
        style: &std::collections::BTreeMap<String, QmlValue>,
        alpha: f32,
    ) {
        let color = Color::parse(&cv_map_str(style, "shadowColor")).unwrap_or(Color::TRANSPARENT);
        if color.a <= 0.0 {
            return;
        }
        let blur = cv_map_num(style, "shadowBlur", 0.0).max(0.0) as f32;
        let ox = cv_map_num(style, "shadowOffsetX", 0.0) as f32;
        let oy = cv_map_num(style, "shadowOffsetY", 0.0) as f32;
        if blur <= 0.0 && ox == 0.0 && oy == 0.0 {
            return;
        }
        let blur_max = 32.0f32.max(blur * 2.0);
        let shadow = Effect {
            blur_enabled: false,
            blur: 0.0,
            blur_max,
            shadow_enabled: true,
            shadow_color: Color {
                r: color.r,
                g: color.g,
                b: color.b,
                a: 1.0,
            },
            shadow_opacity: (color.a * alpha).clamp(0.0, 1.0),
            shadow_blur: (blur / blur_max).clamp(0.0, 1.0),
            shadow_offset: [ox, oy],
            brightness: 0.0,
            contrast: 0.0,
            saturation: 1.0,
            colorization: 0.0,
            colorization_color: Color::WHITE,
        };
        self.scene.set_effect(node, Some(shadow));
    }

    fn emit_canvas_draw(
        &mut self,
        parent: NodeId,
        cmd: &std::collections::BTreeMap<String, QmlValue>,
        clip: Option<RectF>,
        canvas_w: f32,
        canvas_h: f32,
    ) {
        let kind = cv_map_str(cmd, "kind");
        let style = match cmd.get("style") {
            Some(QmlValue::Map(map)) => map.clone(),
            _ => std::collections::BTreeMap::new(),
        };
        let m = cv_cmd_transform(cmd);
        let alpha = cv_map_num(&style, "globalAlpha", 1.0).clamp(0.0, 1.0) as f32;
        if alpha <= 0.0 {
            return;
        }
        match kind.as_str() {
            "fillRect" | "strokeRect" => {
                let x = cv_map_num(cmd, "x", 0.0) as f32;
                let y = cv_map_num(cmd, "y", 0.0) as f32;
                let w = cv_map_num(cmd, "w", 0.0) as f32;
                let h = cv_map_num(cmd, "h", 0.0) as f32;
                if w == 0.0 || h == 0.0 {
                    return;
                }
                let (x0, y0, x1, y1) = (x.min(x + w), y.min(y + h), x.max(x + w), y.max(y + h));
                let draw_parent = self.canvas_clip_parent(parent, clip, canvas_w, canvas_h);
                if kind == "fillRect" && cv_is_identity(m) {
                    if let Some(pattern_source) =
                        cv_style_pattern_source(&style, "fillStyle", self.engine)
                    {
                        let path = resolve_image_path(&pattern_source, self.base_dir.as_deref());
                        let node = self.scene.push_node(
                            Some(draw_parent),
                            NodeKind::Image {
                                source: ImageSource::from_path(path),
                                fit: if cv_map_bool(&style, "__pattern_once", false) {
                                    ImageFit::Fill
                                } else {
                                    ImageFit::Tile
                                },
                            },
                        );
                        self.scene.set_translation(node, x0, y0);
                        self.scene.set_size(node, x1 - x0, y1 - y0);
                        self.scene.set_opacity(node, alpha);
                        self.apply_canvas_shadow(node, &style, alpha);
                        return;
                    }
                    let paint = cv_style_paint(&style, "fillStyle", self.engine);
                    if let Some(gradient) = paint.gradient {
                        let path = ShapePath {
                            start: [x0, y0],
                            commands: vec![
                                PathCommand::LineTo([x1, y0]),
                                PathCommand::LineTo([x1, y1]),
                                PathCommand::LineTo([x0, y1]),
                                PathCommand::Close,
                            ],
                            fill: Some(paint.color),
                            fill_gradient: Some(gradient),
                            stroke: None,
                            fill_rule: kani_render::FillRule::NonZero,
                        };
                        let node = self
                            .scene
                            .push_node(Some(draw_parent), NodeKind::Shape { paths: vec![path] });
                        self.scene
                            .set_size(node, canvas_w.max(1.0), canvas_h.max(1.0));
                        self.scene.set_opacity(node, alpha);
                        self.apply_canvas_shadow(node, &style, alpha);
                        return;
                    }
                    let node = self.scene.push_node(
                        Some(draw_parent),
                        NodeKind::Rect {
                            color: paint.color,
                            radius: 0.0,
                            border: None,
                            gradient: None,
                        },
                    );
                    self.scene.set_translation(node, x0, y0);
                    self.scene.set_size(node, x1 - x0, y1 - y0);
                    self.scene.set_opacity(node, alpha);
                    self.apply_canvas_shadow(node, &style, alpha);
                    return;
                }
                let corners = [
                    cv_transform_point(m, x0, y0),
                    cv_transform_point(m, x1, y0),
                    cv_transform_point(m, x1, y1),
                    cv_transform_point(m, x0, y1),
                ];
                let mut path = ShapePath::new(corners[0]);
                path.commands.push(PathCommand::LineTo(corners[1]));
                path.commands.push(PathCommand::LineTo(corners[2]));
                path.commands.push(PathCommand::LineTo(corners[3]));
                path.commands.push(PathCommand::Close);
                if kind == "fillRect" {
                    cv_apply_fill(&mut path, &style, "fillStyle", self.engine);
                } else {
                    cv_apply_stroke(&mut path, &style, "strokeStyle", self.engine, m);
                }
                let node = self
                    .scene
                    .push_node(Some(draw_parent), NodeKind::Shape { paths: vec![path] });
                self.scene
                    .set_size(node, canvas_w.max(1.0), canvas_h.max(1.0));
                self.scene.set_opacity(node, alpha);
                self.apply_canvas_shadow(node, &style, alpha);
            }
            "fill" | "stroke" => {
                let path_ops = cv_map_array(cmd, "path");
                let mut shape = cv_build_shape_path(&path_ops, m);
                if shape.commands.is_empty() {
                    return;
                }
                if kind == "fill" {
                    cv_apply_fill(&mut shape, &style, "fillStyle", self.engine);
                    shape.fill_rule = if cv_map_str(cmd, "rule") == "evenodd" {
                        kani_render::FillRule::EvenOdd
                    } else {
                        kani_render::FillRule::NonZero
                    };
                } else {
                    cv_apply_stroke(&mut shape, &style, "strokeStyle", self.engine, m);
                }
                if shape.fill.is_none() && shape.fill_gradient.is_none() && shape.stroke.is_none() {
                    return;
                }
                let draw_parent = self.canvas_clip_parent(parent, clip, canvas_w, canvas_h);
                let node = self
                    .scene
                    .push_node(Some(draw_parent), NodeKind::Shape { paths: vec![shape] });
                self.scene
                    .set_size(node, canvas_w.max(1.0), canvas_h.max(1.0));
                self.scene.set_opacity(node, alpha);
                self.apply_canvas_shadow(node, &style, alpha);
            }
            "fillText" | "strokeText" => {
                let text = cv_map_str(cmd, "text");
                if text.is_empty() {
                    return;
                }
                let x = cv_map_num(cmd, "x", 0.0) as f32;
                let y = cv_map_num(cmd, "y", 0.0) as f32;
                let font = cv_map_str(&style, "font");
                let (font_size, weight, italic, family) = cv_parse_canvas_font(&font);
                let paint = cv_style_paint(
                    &style,
                    if kind == "fillText" {
                        "fillStyle"
                    } else {
                        "strokeStyle"
                    },
                    self.engine,
                );
                let color = paint
                    .gradient
                    .as_ref()
                    .map(cv_gradient_first_color)
                    .unwrap_or(paint.color);
                let align = cv_map_str(&style, "textAlign");
                let baseline = cv_map_str(&style, "textBaseline");
                let approx_width = text.chars().count() as f32 * font_size * 0.55;
                let align_offset = match align.as_str() {
                    "center" => -approx_width * 0.5,
                    "right" | "end" => -approx_width,
                    _ => 0.0,
                };
                let baseline_offset = match baseline.as_str() {
                    "top" | "hanging" => 0.0,
                    "middle" => -font_size * 0.5,
                    "bottom" | "ideographic" => -font_size,
                    _ => -font_size * 0.8,
                };
                let local_x = x + align_offset;
                let local_y = y + baseline_offset;
                let world = cv_transform_point(m, local_x, local_y);
                let mut text_style = TextStyle::default();
                text_style.font_size = font_size.max(1.0);
                text_style.weight = weight;
                text_style.italic = italic;
                if !family.is_empty() {
                    text_style.font_family = family;
                }
                text_style.horizontal_alignment = HorizontalAlignment::Left;
                text_style.vertical_alignment = VerticalAlignment::Top;
                let draw_parent = self.canvas_clip_parent(parent, clip, canvas_w, canvas_h);
                let node = self.scene.push_node(
                    Some(draw_parent),
                    NodeKind::Text {
                        text,
                        style: text_style,
                        color,
                    },
                );
                self.scene.set_translation(node, world[0], world[1]);
                cv_apply_matrix_transform(&mut self.scene, node, m);
                self.scene.set_size(node, 0.0, 0.0);
                self.scene.set_opacity(node, alpha);
                self.apply_canvas_shadow(node, &style, alpha);
            }
            "drawImage" => {
                let source = cv_map_str(cmd, "image");
                if source.trim().is_empty() {
                    return;
                }
                let path = resolve_image_path(&source, self.base_dir.as_deref());
                let mut dw = cv_map_num(cmd, "w", 0.0) as f32;
                let mut dh = cv_map_num(cmd, "h", 0.0) as f32;
                if dw <= 0.0 || dh <= 0.0 {
                    if let Ok((iw, ih)) = image::image_dimensions(&path) {
                        if dw <= 0.0 {
                            dw = iw as f32;
                        }
                        if dh <= 0.0 {
                            dh = ih as f32;
                        }
                    }
                }
                if dw <= 0.0 || dh <= 0.0 {
                    return;
                }
                let dx = cv_map_num(cmd, "x", 0.0) as f32;
                let dy = cv_map_num(cmd, "y", 0.0) as f32;
                let world = cv_transform_point(m, dx, dy);
                let draw_parent = self.canvas_clip_parent(parent, clip, canvas_w, canvas_h);
                let node = self.scene.push_node(
                    Some(draw_parent),
                    NodeKind::Image {
                        source: ImageSource::from_path(path),
                        fit: ImageFit::Fill,
                    },
                );
                self.scene.set_translation(node, world[0], world[1]);
                cv_apply_matrix_transform(&mut self.scene, node, m);
                self.scene.set_size(node, dw, dh);
                self.scene.set_opacity(node, alpha);
                self.apply_canvas_shadow(node, &style, alpha);
            }
            _ => {}
        }
    }

    fn push_shader_effect_source(
        &mut self,
        parent: Option<NodeId>,
        object: ObjectId,
        depth: usize,
    ) -> NodeId {
        let node = self.scene.push_node(parent, NodeKind::Group);
        self.apply_common(node, object);
        let live = self.read_bool(object, "live", true);
        if let Some(source) = self.read_object_property(object, "sourceItem") {
            if source != object && !self.effect_stack.contains(&source) {
                let allow = self.allow_hidden;
                self.allow_hidden = true;
                self.effect_stack.push(object);
                self.effect_stack.push(source);
                if let Some(clone) = self.push_object(Some(node), source, depth + 1) {
                    // Capture the source item's local content (ignore its own
                    // x/y translation), matching ShaderEffectSource texture
                    // semantics.
                    self.scene.set_translation(clone, 0.0, 0.0);
                    self.scene.set_visible(clone, true);
                }
                self.effect_stack.pop();
                self.effect_stack.pop();
                self.allow_hidden = allow;
                if let Some(capture) = self.capture_source_object(source, object, depth) {
                    self.scene.set_capture(node, Some(capture));
                }
            } else if source == object || self.effect_stack.contains(&source) {
                self.diagnostics.push(format!(
                    "ShaderEffectSource {object}: recursive sourceItem capture ignored"
                ));
            }
        } else {
            // No source item: expose an explicit transparent capture so
            // shaders sampling this source see a valid texture.
            let size = self.read_capture_texture_size(object, None);
            let uid = self
                .read_number(object, "__kaniCaptureUid", 0.0)
                .max(0.0)
                .round() as u64;
            let sid = if uid != 0 {
                uid
            } else {
                ((self.engine as *const Engine as u64) << 20) ^ object.0
            };
            self.scene.set_capture(
                node,
                Some(CaptureDef {
                    key: format!("capture:{sid}:{}", self.read_capture_generation(object)),
                    scene: Scene::new(),
                    texture_size: size,
                    live,
                    hide_source: self.read_bool(object, "hideSource", false),
                    recursive: self.read_bool(object, "recursive", false),
                    generation: self.read_capture_generation(object),
                }),
            );
        }
        let children: Vec<ObjectId> = self.engine.children(object).to_vec();
        for child in children {
            if Some(child) == self.read_object_property(object, "sourceItem") {
                continue;
            }
            self.push_object(Some(node), child, depth + 1);
        }
        node
    }

    fn read_capture_generation(&self, object: ObjectId) -> u64 {
        self.read_number(object, "__kaniCaptureGen", 0.0)
            .max(0.0)
            .round() as u64
    }

    fn read_capture_texture_size(&self, wrapper: ObjectId, source: Option<ObjectId>) -> [u32; 2] {
        if let Ok(QmlValue::Map(map)) = self.engine.get_property(wrapper, "textureSize") {
            let w = map.get("width").and_then(QmlValue::as_f64).unwrap_or(0.0);
            let h = map.get("height").and_then(QmlValue::as_f64).unwrap_or(0.0);
            if w >= 1.0 && h >= 1.0 {
                return [w.round() as u32, h.round() as u32];
            }
        }
        if let Ok(QmlValue::Array(items)) = self.engine.get_property(wrapper, "textureSize") {
            if items.len() >= 2 {
                let w = items[0].as_f64().unwrap_or(0.0);
                let h = items[1].as_f64().unwrap_or(0.0);
                if w >= 1.0 && h >= 1.0 {
                    return [w.round() as u32, h.round() as u32];
                }
            }
        }
        let mut w = self.read_number(wrapper, "width", 0.0);
        if w <= 0.0 {
            w = self.read_number(wrapper, "implicitWidth", 0.0);
        }
        let mut h = self.read_number(wrapper, "height", 0.0);
        if h <= 0.0 {
            h = self.read_number(wrapper, "implicitHeight", 0.0);
        }
        if w <= 0.0 || h <= 0.0 {
            if let Some(src) = source {
                if w <= 0.0 {
                    w = self.read_number(src, "width", 0.0);
                }
                if h <= 0.0 {
                    h = self.read_number(src, "height", 0.0);
                }
            }
        }
        [
            (w.max(1.0).round() as u32).max(1),
            (h.max(1.0).round() as u32).max(1),
        ]
    }

    /// Builds an offscreen capture of `source` as seen from `wrapper`.
    fn capture_source_object(
        &mut self,
        source: ObjectId,
        wrapper: ObjectId,
        depth: usize,
    ) -> Option<CaptureDef> {
        if source == wrapper || self.effect_stack.contains(&source) {
            self.diagnostics.push(format!(
                "ShaderEffectSource/ShaderEffect {wrapper}: recursive capture of item {source} ignored"
            ));
            return None;
        }
        let live = self.read_bool(wrapper, "live", true);
        let generation = self.read_capture_generation(wrapper);
        let texture_size = self.read_capture_texture_size(wrapper, Some(source));
        let uid = self
            .read_number(wrapper, "__kaniCaptureUid", 0.0)
            .max(0.0)
            .round() as u64;
        let storage_id = if uid != 0 {
            uid
        } else {
            ((self.engine as *const Engine as u64) << 20) ^ wrapper.0
        };
        let cache_key = (storage_id as usize, 0);
        if !live {
            if let Some(entry) = frozen_capture_cache()
                .lock()
                .ok()
                .and_then(|cache| cache.get(&cache_key).cloned())
            {
                if entry.0 == generation {
                    return Some(CaptureDef {
                        key: format!("capture:{storage_id}:{generation}"),
                        scene: entry.1,
                        texture_size,
                        live,
                        hide_source: self.read_bool(wrapper, "hideSource", false),
                        recursive: self.read_bool(wrapper, "recursive", false),
                        generation,
                    });
                }
            }
        }
        let mut stack = self.effect_stack.clone();
        stack.push(wrapper);
        stack.push(source);
        let mut builder = SceneBuilder {
            engine: self.engine,
            base_dir: self.base_dir,
            video_frames: self.video_frames,
            scene: Scene::new(),
            diagnostics: Vec::new(),
            layer_groups: self.layer_groups.clone(),
            effect_stack: stack,
            exclude_windows: true,
            hidden_sources: self.hidden_sources.clone(),
            allow_hidden: true,
            pending_shader_textures: Vec::new(),
        };
        let mut captured = Scene::new();
        if let Some(root) = builder.push_object(None, source, depth + 1) {
            builder.scene.set_translation(root, 0.0, 0.0);
            builder.scene.set_visible(root, true);
            captured = builder.scene;
        }
        // Nested diagnostics are only propagated for cycles/errors.
        for diag in builder.diagnostics {
            if diag.contains("recursive") || diag.contains("cycle") {
                self.diagnostics.push(diag);
            }
        }
        if !live {
            if let Ok(mut cache) = frozen_capture_cache().lock() {
                if cache.len() > 512 {
                    cache.clear();
                }
                cache.insert(cache_key, (generation, captured.clone(), texture_size));
            }
        }
        Some(CaptureDef {
            key: format!("capture:{storage_id}:{generation}"),
            scene: captured,
            texture_size,
            live,
            hide_source: self.read_bool(wrapper, "hideSource", false),
            recursive: self.read_bool(wrapper, "recursive", false),
            generation,
        })
    }

    fn shader_texture_from_object(
        &mut self,
        owner: ObjectId,
        name: &str,
        source: ObjectId,
        depth: usize,
    ) -> Option<ShaderTextureBinding> {
        let type_name = self.engine.type_name(source).unwrap_or("").to_string();
        if type_name == "ShaderEffectSource" {
            let inner = self.read_object_property(source, "sourceItem");
            let capture = if let Some(inner) = inner {
                self.capture_source_object(inner, source, depth)
            } else {
                let uid = self
                    .read_number(source, "__kaniCaptureUid", 0.0)
                    .max(0.0)
                    .round() as u64;
                let sid = if uid != 0 {
                    uid
                } else {
                    ((self.engine as *const Engine as u64) << 20) ^ source.0
                };
                Some(CaptureDef {
                    key: format!("capture:{sid}:{}", self.read_capture_generation(source)),
                    scene: Scene::new(),
                    texture_size: self.read_capture_texture_size(source, None),
                    live: self.read_bool(source, "live", true),
                    hide_source: self.read_bool(source, "hideSource", false),
                    recursive: self.read_bool(source, "recursive", false),
                    generation: self.read_capture_generation(source),
                })
            };
            return capture.map(|capture| ShaderTextureBinding {
                name: name.to_string(),
                source: ShaderTextureSource::Capture(Box::new(capture)),
            });
        }
        if source == owner || self.effect_stack.contains(&source) {
            self.diagnostics.push(format!(
                "ShaderEffect {owner}: recursive texture source {name} ignored"
            ));
            return None;
        }
        // Arbitrary items are captured through the same offscreen capture path.
        let capture = self.capture_source_object(source, owner, depth)?;
        Some(ShaderTextureBinding {
            name: name.to_string(),
            source: ShaderTextureSource::Capture(Box::new(capture)),
        })
    }

    fn read_mask_def(&mut self, object: ObjectId) -> Option<MaskDef> {
        if !self.read_bool(object, "maskEnabled", false) {
            return None;
        }
        let mask_source = self.read_object_property(object, "maskSource")?;
        if mask_source == object || self.effect_stack.contains(&mask_source) {
            self.diagnostics.push(format!(
                "MultiEffect {object}: recursive or invalid maskSource ignored"
            ));
            return None;
        }
        let effect_x = self.read_number(object, "x", 0.0) as f32;
        let effect_y = self.read_number(object, "y", 0.0) as f32;
        let mut stack = self.effect_stack.clone();
        stack.push(mask_source);
        let mut builder = SceneBuilder {
            engine: self.engine,
            base_dir: self.base_dir,
            video_frames: self.video_frames,
            scene: Scene::new(),
            diagnostics: Vec::new(),
            layer_groups: self.layer_groups.clone(),
            effect_stack: stack,
            exclude_windows: true,
            hidden_sources: self.hidden_sources.clone(),
            allow_hidden: true,
            pending_shader_textures: Vec::new(),
        };
        if let Some(root) = builder.push_object(None, mask_source, 0) {
            let mask_local = builder
                .scene
                .node(root)
                .map(|n| n.transform.translation)
                .unwrap_or([0.0, 0.0]);
            builder
                .scene
                .set_translation(root, effect_x + mask_local[0], effect_y + mask_local[1]);
            builder.scene.set_visible(root, true);
            self.diagnostics.extend(builder.diagnostics);
            Some(MaskDef {
                scene: builder.scene,
                invert: self.read_bool(object, "maskInvert", false),
            })
        } else {
            None
        }
    }

    fn push_rect_node(
        &mut self,
        parent: NodeId,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        color: Color,
        radius: f32,
        border: Option<Border>,
        gradient: Option<Gradient>,
    ) -> NodeId {
        let node = self.scene.push_node(
            Some(parent),
            NodeKind::Rect {
                color,
                radius: radius.max(0.0),
                border,
                gradient,
            },
        );
        self.scene.set_size(node, width.max(0.0), height.max(0.0));
        self.scene.set_translation(node, x, y);
        node
    }

    fn push_text_node(
        &mut self,
        parent: NodeId,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        text: &str,
        style: TextStyle,
        color: Color,
    ) -> Option<NodeId> {
        if text.is_empty() || width <= 0.0 || height <= 0.0 {
            return None;
        }
        let node = self.scene.push_node(
            Some(parent),
            NodeKind::Text {
                text: text.to_string(),
                style,
                color,
            },
        );
        self.scene.set_size(node, width, height);
        self.scene.set_translation(node, x, y);
        Some(node)
    }

    fn push_shape_node(
        &mut self,
        parent: NodeId,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
        paths: Vec<ShapePath>,
    ) -> NodeId {
        let node = self
            .scene
            .push_node(Some(parent), NodeKind::Shape { paths });
        self.scene.set_size(node, width.max(0.0), height.max(0.0));
        self.scene.set_translation(node, x, y);
        node
    }

    fn read_optional_color(&self, object: ObjectId, name: &str) -> Option<Color> {
        match self.engine.get_property(object, name) {
            Ok(QmlValue::String(text)) if !text.trim().is_empty() => Color::parse(&text).ok(),
            _ => None,
        }
    }

    fn read_palette_color(&self, object: ObjectId, role: &str, fallback: Color) -> Color {
        match self.engine.get_property(object, "palette") {
            Ok(QmlValue::Map(map)) => map
                .get(role)
                .and_then(|v| match v {
                    QmlValue::String(s) => Color::parse(s).ok(),
                    _ => None,
                })
                .unwrap_or(fallback),
            Ok(QmlValue::Object(id)) => self.read_optional_color(id, role).unwrap_or(fallback),
            _ => fallback,
        }
    }

    fn read_accent(&self, object: ObjectId) -> Color {
        for name in ["accent", "accentColor", "highlightColor", "systemAccent"] {
            if let Some(color) = self.read_optional_color(object, name) {
                return color;
            }
        }
        self.read_palette_color(object, "highlight", css_color("#308cc6"))
    }

    fn read_padding(&self, object: ObjectId, default: f32) -> (f32, f32, f32, f32) {
        let padding = self.read_number(object, "padding", 0.0).max(0.0) as f32;
        let base = if padding > 0.0 { padding } else { default };
        let mut left = self.read_number(object, "leftPadding", 0.0).max(0.0) as f32;
        let mut right = self.read_number(object, "rightPadding", 0.0).max(0.0) as f32;
        let mut top = self.read_number(object, "topPadding", 0.0).max(0.0) as f32;
        let mut bottom = self.read_number(object, "bottomPadding", 0.0).max(0.0) as f32;
        if left <= 0.0 {
            left = base;
        }
        if right <= 0.0 {
            right = base;
        }
        if top <= 0.0 {
            top = base;
        }
        if bottom <= 0.0 {
            bottom = base;
        }
        (left, right, top, bottom)
    }

    fn read_icon_source(&self, object: ObjectId, names: &[&str], size: f32) -> Option<ImageSource> {
        let mut raw = String::new();
        for name in names {
            let value = self.read_string(object, name, "");
            if !value.trim().is_empty() {
                raw = value;
                break;
            }
        }
        if raw.trim().is_empty() {
            // QtQuick.Controls icon grouped value may be a map/object.
            if let Ok(QmlValue::Map(map)) = self.engine.get_property(object, "icon") {
                if let Some(QmlValue::String(s)) = map.get("source") {
                    if !s.trim().is_empty() {
                        raw = s.clone();
                    }
                }
                if raw.trim().is_empty() {
                    if let Some(QmlValue::String(s)) = map.get("name") {
                        raw = s.clone();
                    }
                }
            }
        }
        let raw = raw.trim();
        if raw.is_empty() {
            return None;
        }
        let stripped = raw.strip_prefix("file://").unwrap_or(raw);
        let path = PathBuf::from(stripped);
        let resolved = if path.is_absolute() {
            Some(path)
        } else if raw.contains('/') || raw.contains('.') {
            let candidate = match self.base_dir {
                Some(dir) => dir.join(&path),
                None => path.clone(),
            };
            if candidate.is_file() {
                Some(candidate)
            } else {
                Some(candidate)
            }
        } else {
            let size = size.max(1.0).round() as u32;
            kani_render::find_theme_icon_cached(raw, size).or_else(|| {
                self.base_dir.as_ref().and_then(|dir| {
                    let candidate = dir.join(raw);
                    candidate.is_file().then_some(candidate)
                })
            })
        };
        resolved.map(ImageSource::Path)
    }

    fn child_effective_size(&self, object: ObjectId) -> (f32, f32) {
        let mut w = self.read_number(object, "width", 0.0).max(0.0) as f32;
        if w <= 0.0 {
            w = self.read_number(object, "implicitWidth", 0.0).max(0.0) as f32;
        }
        let mut h = self.read_number(object, "height", 0.0).max(0.0) as f32;
        if h <= 0.0 {
            h = self.read_number(object, "implicitHeight", 0.0).max(0.0) as f32;
        }
        (w, h)
    }

    fn push_icon_image(&mut self, parent: Option<NodeId>, object: ObjectId) -> NodeId {
        let mut source = self.read_string(object, "source", "");
        if source.trim().is_empty() {
            let icon_name = self.read_string(object, "icon", "");
            if !icon_name.trim().is_empty() {
                source = icon_name;
            }
        }
        let implicit_size = self.read_number(object, "implicitSize", 0.0).max(0.0) as f32;
        let mut width = self.read_number(object, "width", 0.0).max(0.0) as f32;
        let mut height = self.read_number(object, "height", 0.0).max(0.0) as f32;
        if width <= 0.0 {
            width = self.read_number(object, "implicitWidth", 0.0).max(0.0) as f32;
        }
        if height <= 0.0 {
            height = self.read_number(object, "implicitHeight", 0.0).max(0.0) as f32;
        }
        if width <= 0.0 && implicit_size > 0.0 {
            width = implicit_size;
        }
        if height <= 0.0 && implicit_size > 0.0 {
            height = implicit_size;
        }
        let resolved = self
            .read_icon_source(object, &["source"], width.max(height).max(implicit_size))
            .unwrap_or_else(|| {
                ImageSource::from_path(resolve_image_path(&source, self.base_dir.as_deref()))
            });
        let fit = self.read_fill_mode(object);
        let node = self.scene.push_node(
            parent,
            NodeKind::Image {
                source: resolved,
                fit,
            },
        );
        self.apply_common(node, object);
        if width > 0.0 || height > 0.0 {
            self.scene.set_size(node, width, height);
        }
        node
    }

    fn push_icon_label(&mut self, parent: Option<NodeId>, object: ObjectId) -> NodeId {
        let node = self.scene.push_node(parent, NodeKind::Group);
        self.apply_common(node, object);
        let icon_size = self.read_number(object, "iconSize", 16.0).max(0.0) as f32;
        let spacing = self.read_number(object, "spacing", 4.0).max(0.0) as f32;
        let text = self.read_string(object, "text", "");
        let color = self.read_color(object, "color", css_color("#202020"));
        let source = self.read_icon_source(object, &["source", "icon"], icon_size.max(1.0));
        let mut style = self.read_text_style(object);
        if style.font_size <= 0.0 {
            style.font_size = (icon_size * 0.75).max(9.0);
        }
        let has_icon = source.is_some();
        let text_width = if text.is_empty() {
            0.0
        } else {
            text.chars().count() as f32 * (icon_size * 0.55).max(4.0)
        };
        let icon_part = if has_icon { icon_size } else { 0.0 };
        let gap = if has_icon && !text.is_empty() {
            spacing
        } else {
            0.0
        };
        let mut width = self.read_number(object, "width", 0.0).max(0.0) as f32;
        let mut height = self.read_number(object, "height", 0.0).max(0.0) as f32;
        if width <= 0.0 {
            width = self.read_number(object, "implicitWidth", 0.0).max(0.0) as f32;
        }
        if height <= 0.0 {
            height = self.read_number(object, "implicitHeight", 0.0).max(0.0) as f32;
        }
        if width <= 0.0 && (icon_part + gap + text_width) > 0.0 {
            width = icon_part + gap + text_width;
        }
        if height <= 0.0 && icon_size > 0.0 {
            height = icon_size;
        }
        self.scene.set_size(node, width, height);
        let mut cursor = 0.0f32;
        if let Some(source) = source {
            let icon = self.scene.push_node(
                Some(node),
                NodeKind::Image {
                    source,
                    fit: ImageFit::Contain,
                },
            );
            self.scene.set_size(icon, icon_size, icon_size);
            self.scene
                .set_translation(icon, 0.0, ((height - icon_size) * 0.5).max(0.0));
            cursor += icon_size + spacing;
        }
        if !text.is_empty() {
            style.horizontal_alignment = HorizontalAlignment::Left;
            style.vertical_alignment = VerticalAlignment::Center;
            let text_w = (width - cursor).max(text_width).max(0.0);
            self.push_text_node(node, cursor, 0.0, text_w, height, &text, style, color);
        }
        node
    }

    fn push_wrapper_rectangle(
        &mut self,
        parent: Option<NodeId>,
        object: ObjectId,
        depth: usize,
    ) -> NodeId {
        let node = self.scene.push_node(parent, NodeKind::Group);
        self.apply_common(node, object);
        let (w, h) = self
            .scene
            .node(node)
            .map(|n| (n.size[0], n.size[1]))
            .unwrap_or((0.0, 0.0));
        let color = self.read_color(object, "color", Color::TRANSPARENT);
        let radius = self.read_number(object, "radius", 0.0).max(0.0) as f32;
        let border = self.read_border(object);
        let inside = self.read_bool(object, "contentInsideBorder", true);
        let under = self.read_bool(object, "contentUnderBorder", false);
        let has_bg = color.a > 0.0 || (border.is_some() && under);
        if has_bg {
            let bg = self.push_rect_node(
                node,
                0.0,
                0.0,
                w,
                h,
                color,
                radius,
                if under { border } else { None },
                None,
            );
            self.scene.set_translation(bg, 0.0, 0.0);
        }
        if inside && border.is_some() && !under {
            if let Some(clip) = self.rounded_clip_for(w, h, border, inside) {
                self.scene.set_rounded_clip(node, Some(clip), radius);
            }
        } else if self.read_bool(object, "clip", false) {
            self.scene
                .set_rounded_clip(node, Some(ClipRect::full(w, h)), radius);
        }
        let children: Vec<ObjectId> = self.engine.children(object).to_vec();
        for child in children {
            if self.is_internal_clip_child(child) {
                continue;
            }
            self.push_object(Some(node), child, depth + 1);
        }
        if !under {
            if let Some(border) = border {
                let overlay = self.push_rect_node(
                    node,
                    0.0,
                    0.0,
                    w,
                    h,
                    Color::TRANSPARENT,
                    radius,
                    Some(border),
                    None,
                );
                self.scene.set_translation(overlay, 0.0, 0.0);
            }
        }
        node
    }

    fn is_internal_clip_child(&self, child: ObjectId) -> bool {
        matches!(
            self.engine.type_name(child),
            Some("border") | Some("clippingRectangleBorder")
        ) || self
            .engine
            .object(child)
            .and_then(|o| o.property("objectName"))
            .map(|p| p.value.to_js_string() == "__clipping_content")
            .unwrap_or(false)
    }

    fn rounded_clip_for(
        &self,
        width: f32,
        height: f32,
        border: Option<Border>,
        inside: bool,
    ) -> Option<ClipRect> {
        if inside {
            if let Some(border) = border {
                let bw = border.width.max(0.0);
                if bw > 0.0 && width > bw * 2.0 && height > bw * 2.0 {
                    return Some(ClipRect::new(bw, bw, width - bw * 2.0, height - bw * 2.0));
                }
            }
        }
        Some(ClipRect::full(width, height))
    }

    fn clipping_radius(&self, object: ObjectId) -> f32 {
        let radius = self.read_number(object, "radius", 0.0).max(0.0) as f32;
        if radius > 0.0 {
            return radius;
        }
        [
            "topLeftRadius",
            "topRightRadius",
            "bottomLeftRadius",
            "bottomRightRadius",
        ]
        .iter()
        .map(|name| self.read_number(object, name, 0.0).max(0.0) as f32)
        .fold(0.0f32, f32::max)
    }

    fn push_clipping_widget(
        &mut self,
        parent: Option<NodeId>,
        object: ObjectId,
        _type_name: &str,
        depth: usize,
    ) -> NodeId {
        let (mut width, mut height) = self.child_effective_size(object);
        if width <= 0.0 {
            width = self.read_number(object, "implicitWidth", 0.0).max(0.0) as f32;
        }
        if height <= 0.0 {
            height = self.read_number(object, "implicitHeight", 0.0).max(0.0) as f32;
        }
        let color = self.read_color(object, "color", Color::TRANSPARENT);
        let radius = self.clipping_radius(object);
        let border = self.read_border(object);
        let under = self.read_bool(object, "contentUnderBorder", false);
        let inside = self.read_bool(object, "contentInsideBorder", true);
        let kind = if color.a > 0.0 || (border.is_some() && under) {
            NodeKind::Rect {
                color,
                radius,
                border: if under { border } else { None },
                gradient: None,
            }
        } else {
            NodeKind::Group
        };
        let node = self.scene.push_node(parent, kind);
        self.apply_common(node, object);
        self.scene.set_size(node, width, height);
        let clip = self.rounded_clip_for(width, height, border, inside);
        self.scene.set_rounded_clip(node, clip, radius);
        let children: Vec<ObjectId> = self.engine.children(object).to_vec();
        for child in children {
            if self.is_internal_clip_child(child) {
                continue;
            }
            self.push_object(Some(node), child, depth + 1);
        }
        if !under {
            if let Some(border) = border {
                let overlay = self.push_rect_node(
                    node,
                    0.0,
                    0.0,
                    width,
                    height,
                    Color::TRANSPARENT,
                    radius,
                    Some(border),
                    None,
                );
                self.scene.set_translation(overlay, 0.0, 0.0);
            }
        }
        node
    }

    fn push_view_child_at(
        &mut self,
        parent: NodeId,
        child: ObjectId,
        x: f32,
        y: f32,
        depth: usize,
    ) -> Option<NodeId> {
        let node = self.push_object(Some(parent), child, depth + 1)?;
        self.scene.set_translation(node, x, y);
        Some(node)
    }

    fn push_view(
        &mut self,
        parent: Option<NodeId>,
        object: ObjectId,
        type_name: &str,
        depth: usize,
    ) -> NodeId {
        let node = self.scene.push_node(parent, NodeKind::Group);
        self.apply_common(node, object);
        let (view_w, view_h) = self
            .scene
            .node(node)
            .map(|n| (n.size[0], n.size[1]))
            .unwrap_or((0.0, 0.0));
        let clip_enabled = self.read_bool(object, "clip", true);
        if clip_enabled {
            self.scene
                .set_clip(node, Some(ClipRect::full(view_w, view_h)));
        }
        if type_name == "Flickable" {
            let children: Vec<ObjectId> = self.engine.children(object).to_vec();
            let mut content_w = self.read_number(object, "contentWidth", 0.0).max(0.0) as f32;
            let mut content_h = self.read_number(object, "contentHeight", 0.0).max(0.0) as f32;
            if content_w <= 0.0 || content_h <= 0.0 {
                let mut max_x = 0.0f32;
                let mut max_y = 0.0f32;
                for child in &children {
                    let x = self.read_number(*child, "x", 0.0) as f32;
                    let y = self.read_number(*child, "y", 0.0) as f32;
                    let (cw, ch) = self.child_effective_size(*child);
                    max_x = max_x.max(x + cw);
                    max_y = max_y.max(y + ch);
                }
                if content_w <= 0.0 {
                    content_w = max_x.max(view_w);
                }
                if content_h <= 0.0 {
                    content_h = max_y.max(view_h);
                }
            }
            let cx = (self.read_number(object, "contentX", 0.0) as f32)
                .clamp(0.0, (content_w - view_w).max(0.0));
            let cy = (self.read_number(object, "contentY", 0.0) as f32)
                .clamp(0.0, (content_h - view_h).max(0.0));
            let content = self.scene.push_node(Some(node), NodeKind::Group);
            self.scene.set_translation(content, -cx, -cy);
            self.scene.set_size(content, content_w, content_h);
            for child in children {
                if self.engine.type_name(child).is_some_and(is_non_visual_type) {
                    continue;
                }
                self.push_object(Some(content), child, depth + 1);
            }
            return node;
        }

        let is_grid = type_name == "GridView";
        let horizontal =
            !is_grid && self.read_number(object, "orientation", 0.0).round() as i64 == 1;
        let spacing = self.read_number(object, "spacing", 0.0).max(0.0) as f32;
        let header_id = self
            .read_object_property(object, "headerItem")
            .or_else(|| self.read_object_property(object, "header"));
        let footer_id = self
            .read_object_property(object, "footerItem")
            .or_else(|| self.read_object_property(object, "footer"));
        let highlight_id = self.read_object_property(object, "highlight");
        let highlight_is_component = highlight_id
            .and_then(|id| self.engine.type_name(id).map(|n| n == "Component"))
            .unwrap_or(false);
        let highlight_item = if highlight_is_component {
            None
        } else {
            highlight_id
        };

        let mut delegates: Vec<(usize, ObjectId, f32, f32)> = Vec::new();
        let mut sections: Vec<(usize, ObjectId, f32, f32)> = Vec::new();
        let mut extras: Vec<ObjectId> = Vec::new();
        let mut header_size = (0.0f32, 0.0f32);
        let mut footer_size = (0.0f32, 0.0f32);
        let children: Vec<ObjectId> = self.engine.children(object).to_vec();
        for child in &children {
            if Some(*child) == header_id {
                header_size = self.child_effective_size(*child);
                continue;
            }
            if Some(*child) == footer_id {
                footer_size = self.child_effective_size(*child);
                continue;
            }
            if Some(*child) == highlight_item {
                continue;
            }
            let index = match self.engine.get_property(*child, "index") {
                Ok(QmlValue::Number(n)) if n.is_finite() && n >= 0.0 => Some(n.round() as usize),
                _ => None,
            };
            let has_model = self.engine.get_property(*child, "model").is_ok()
                && self
                    .engine
                    .get_property(*child, "model")
                    .ok()
                    .is_some_and(|v| {
                        matches!(
                            v,
                            QmlValue::Map(_)
                                | QmlValue::Array(_)
                                | QmlValue::Object(_)
                                | QmlValue::String(_)
                                | QmlValue::Number(_)
                                | QmlValue::Null
                        )
                    });
            if let Some(index) = index {
                let (w, h) = self.child_effective_size(*child);
                if has_model {
                    delegates.push((index, *child, w, h));
                    continue;
                }
                if self.engine.get_property(*child, "section").is_ok() {
                    sections.push((index, *child, w, h));
                    continue;
                }
            }
            extras.push(*child);
        }
        delegates.sort_by_key(|entry| entry.0);
        sections.sort_by_key(|entry| entry.0);

        let mut placed: Vec<(usize, ObjectId, f32, f32, f32, f32)> = Vec::new();
        let base_content_w: f32;
        let base_content_h: f32;
        if is_grid {
            let cell_w = self.read_number(object, "cellWidth", 100.0).max(0.0) as f32;
            let cell_h = self.read_number(object, "cellHeight", 100.0).max(0.0) as f32;
            let count = delegates.len();
            let flow = self.read_number(object, "flow", 0.0).round() as i64;
            let columns = if flow == 1 && view_h > 0.0 && cell_h + spacing > 0.0 {
                (((view_h + spacing) / (cell_h + spacing)).floor() as usize).max(1)
            } else if view_w > 0.0 && cell_w + spacing > 0.0 {
                (((view_w + spacing) / (cell_w + spacing)).floor() as usize).max(1)
            } else {
                1
            };
            let rows = if flow == 1 && view_h > 0.0 && cell_h + spacing > 0.0 {
                (((view_h + spacing) / (cell_h + spacing)).floor() as usize).max(1)
            } else if count > 0 {
                count.div_ceil(columns)
            } else {
                0
            };
            let total_cols = if flow == 1 && rows > 0 {
                count.div_ceil(rows).max(1)
            } else {
                columns.min(count.max(1))
            };
            let total_rows = if flow == 1 && rows > 0 {
                count.div_ceil(total_cols).max(1)
            } else {
                count.div_ceil(columns).max(1)
            };
            for (order, (index, child, w, h)) in delegates.iter().copied().enumerate() {
                let (row, col) = if flow == 1 && rows > 0 {
                    (order % rows.max(1), order / rows.max(1))
                } else {
                    (order / columns.max(1), order % columns.max(1))
                };
                let x = col as f32 * (cell_w + spacing);
                let y = row as f32 * (cell_h + spacing);
                placed.push((
                    index,
                    child,
                    x,
                    y,
                    if w > 0.0 { w } else { cell_w },
                    if h > 0.0 { h } else { cell_h },
                ));
            }
            base_content_w = if count == 0 {
                0.0
            } else {
                total_cols.max(1) as f32 * cell_w + total_cols.saturating_sub(1) as f32 * spacing
            };
            base_content_h = if count == 0 {
                0.0
            } else {
                total_rows.max(1) as f32 * cell_h + total_rows.saturating_sub(1) as f32 * spacing
            };
        } else if horizontal {
            let mut cursor = 0.0f32;
            let mut max_cross = 0.0f32;
            for (index, child, w, h) in delegates.iter().copied() {
                let extent = if w > 0.0 { w } else { 1.0 };
                placed.push((index, child, cursor, 0.0, extent, h));
                cursor += extent + spacing;
                max_cross = max_cross.max(h);
            }
            base_content_w = if placed.is_empty() {
                0.0
            } else {
                (cursor - spacing).max(0.0)
            };
            base_content_h = max_cross.max(view_h);
        } else {
            let mut cursor = 0.0f32;
            let mut max_cross = 0.0f32;
            for (index, child, w, h) in delegates.iter().copied() {
                let extent = if h > 0.0 { h } else { 1.0 };
                placed.push((index, child, 0.0, cursor, w, extent));
                cursor += extent + spacing;
                max_cross = max_cross.max(w);
            }
            base_content_h = if placed.is_empty() {
                0.0
            } else {
                (cursor - spacing).max(0.0)
            };
            base_content_w = max_cross.max(view_w);
        }

        let main_is_horizontal = horizontal;
        let header_extent = if main_is_horizontal {
            header_size.0
        } else {
            header_size.1
        };
        let footer_extent = if main_is_horizontal {
            footer_size.0
        } else {
            footer_size.1
        };
        // Position section delegates at the first delegate of each section and
        // insert their extent ahead of that delegate and following ones.
        let mut section_layout: Vec<(usize, ObjectId, f32, f32, f32, f32, f32)> = Vec::new();
        let mut accumulated = 0.0f32;
        for (section_index, section_id, sw, sh) in sections.iter().copied() {
            let extent = if main_is_horizontal {
                if sw > 0.0 { sw } else { 32.0 }
            } else if sh > 0.0 {
                sh
            } else {
                24.0
            };
            let base_start = placed
                .iter()
                .find(|entry| entry.0 == section_index)
                .map(|entry| if main_is_horizontal { entry.2 } else { entry.3 })
                .unwrap_or(0.0);
            let pos = base_start + header_extent + accumulated;
            let (final_x, final_y, final_w, final_h) = if main_is_horizontal {
                (pos, 0.0, extent, if sh > 0.0 { sh } else { view_h })
            } else {
                (0.0, pos, if sw > 0.0 { sw } else { view_w }, extent)
            };
            section_layout.push((
                section_index,
                section_id,
                final_x,
                final_y,
                final_w,
                final_h,
                extent,
            ));
            accumulated += extent;
        }
        let total_section_extent = accumulated;

        let mut final_delegates: Vec<(usize, ObjectId, f32, f32, f32, f32)> = Vec::new();
        for (index, child, bx, by, w, h) in placed {
            let mut shift = 0.0f32;
            for (sec_index, _, _, _, _, _, extent) in &section_layout {
                if *sec_index <= index {
                    shift += *extent;
                }
            }
            let (fx, fy) = if is_grid {
                (bx, by + header_extent + shift)
            } else if main_is_horizontal {
                (bx + header_extent + shift, by)
            } else {
                (bx, by + header_extent + shift)
            };
            final_delegates.push((index, child, fx, fy, w, h));
        }

        let content_w;
        let content_h;
        if is_grid {
            content_w = base_content_w.max(view_w);
            content_h =
                (header_extent + base_content_h + total_section_extent + footer_extent).max(view_h);
        } else if main_is_horizontal {
            content_w =
                (header_extent + base_content_w + total_section_extent + footer_extent).max(view_w);
            content_h = base_content_h.max(view_h);
        } else {
            content_w = base_content_w.max(view_w);
            content_h =
                (header_extent + base_content_h + total_section_extent + footer_extent).max(view_h);
        }
        let cx = (self.read_number(object, "contentX", 0.0) as f32)
            .clamp(0.0, (content_w - view_w).max(0.0));
        let cy = (self.read_number(object, "contentY", 0.0) as f32)
            .clamp(0.0, (content_h - view_h).max(0.0));
        let content = self.scene.push_node(Some(node), NodeKind::Group);
        self.scene.set_translation(content, -cx, -cy);
        self.scene.set_size(content, content_w, content_h);

        let cache = self.read_number(object, "cacheBuffer", 0.0).max(0.0) as f32;
        let visible = RectF {
            x: cx - cache,
            y: cy - cache,
            width: view_w + cache * 2.0,
            height: view_h + cache * 2.0,
        };
        let intersects = |x: f32, y: f32, w: f32, h: f32| -> bool {
            let r = RectF {
                x,
                y,
                width: w.max(0.0),
                height: h.max(0.0),
            };
            !r.intersect(&visible).is_empty()
        };

        // Current item highlight.
        let current_index = self.read_number(object, "currentIndex", -1.0).round() as i64;
        if current_index >= 0 {
            if let Some(&(_, _, dx, dy, dw, dh)) = final_delegates
                .iter()
                .find(|entry| entry.0 as i64 == current_index)
            {
                if let Some(highlight_item) = highlight_item {
                    self.push_view_child_at(content, highlight_item, dx, dy, depth);
                } else if highlight_is_component {
                    let accent = self.read_accent(object);
                    self.push_rect_node(
                        content,
                        dx,
                        dy,
                        dw.max(view_w),
                        dh,
                        Color { a: 0.45, ..accent },
                        0.0,
                        None,
                        None,
                    );
                }
            }
        }

        // Header and footer.
        if let Some(header_id) = header_id {
            if !self
                .engine
                .type_name(header_id)
                .is_some_and(is_non_visual_type)
            {
                let (hx, hy, hw, hh) = if main_is_horizontal {
                    (0.0, 0.0, header_extent, header_size.1.max(view_h))
                } else {
                    (0.0, 0.0, header_size.0.max(view_w), header_extent)
                };
                if intersects(hx, hy, hw, hh) {
                    self.push_view_child_at(content, header_id, hx, hy, depth);
                }
            }
        }
        if let Some(footer_id) = footer_id {
            if !self
                .engine
                .type_name(footer_id)
                .is_some_and(is_non_visual_type)
            {
                let (fx, fy, fw, fh) = if is_grid {
                    (
                        0.0,
                        header_extent + base_content_h + total_section_extent,
                        footer_size.0.max(view_w),
                        footer_extent,
                    )
                } else if main_is_horizontal {
                    (
                        header_extent + base_content_w + total_section_extent,
                        0.0,
                        footer_extent,
                        footer_size.1.max(view_h),
                    )
                } else {
                    (
                        0.0,
                        header_extent + base_content_h + total_section_extent,
                        footer_size.0.max(view_w),
                        footer_extent,
                    )
                };
                if intersects(fx, fy, fw, fh) {
                    self.push_view_child_at(content, footer_id, fx, fy, depth);
                }
            }
        }
        for (_, section_id, fx, fy, fw, fh, _) in section_layout {
            if intersects(fx, fy, fw, fh) {
                self.push_view_child_at(content, section_id, fx, fy, depth);
            }
        }
        for (_, child, fx, fy, w, h) in final_delegates {
            let w = if w > 0.0 { w } else { view_w };
            let h = if h > 0.0 { h } else { view_h };
            if intersects(fx, fy, w, h) {
                self.push_view_child_at(content, child, fx, fy, depth);
            }
        }
        for extra in extras {
            if self.engine.type_name(extra).is_some_and(is_non_visual_type) {
                continue;
            }
            self.push_object(Some(content), extra, depth + 1);
        }
        node
    }

    fn push_control(
        &mut self,
        parent: Option<NodeId>,
        object: ObjectId,
        type_name: &str,
        depth: usize,
    ) -> NodeId {
        let group = self.scene.push_node(parent, NodeKind::Group);
        self.apply_common(group, object);
        let (w, h) = self
            .scene
            .node(group)
            .map(|n| (n.size[0], n.size[1]))
            .unwrap_or((0.0, 0.0));
        let enabled = self.read_bool(object, "enabled", true);
        let pressed =
            self.read_bool(object, "pressed", false) || self.read_bool(object, "down", false);
        let hovered = self.read_bool(object, "hovered", false);
        let check_state = self.read_number(object, "checkState", 0.0).round() as i64;
        let checked = self.read_bool(object, "checked", false) || check_state == 2;
        let highlighted = self.read_bool(object, "highlighted", false);
        let active_focus =
            self.read_bool(object, "activeFocus", false) || self.read_bool(object, "focus", false);
        let flat = self.read_bool(object, "flat", false)
            || (type_name == "ToolButton" && self.read_bool(object, "autoRaise", false));
        let selected_tab = if type_name == "TabButton" {
            if self.read_bool(object, "checked", false) {
                true
            } else if let Some(parent_id) = self.engine.parent(object) {
                if self.engine.type_name(parent_id) == Some("TabBar") {
                    let current = self.read_number(parent_id, "currentIndex", 0.0).round() as i64;
                    self.engine
                        .children(parent_id)
                        .iter()
                        .filter(|id| self.engine.type_name(**id) == Some("TabButton"))
                        .position(|id| *id == object)
                        .map(|idx| idx as i64 == current)
                        .unwrap_or(false)
                } else {
                    false
                }
            } else {
                false
            }
        } else {
            false
        };

        let accent = self.read_accent(object);
        let palette_window = self.read_palette_color(object, "window", css_color("#f0f0f0"));
        let palette_window_text =
            self.read_palette_color(object, "windowText", css_color("#202020"));
        let palette_base = self.read_palette_color(object, "base", css_color("#ffffff"));
        let palette_text = self.read_palette_color(object, "text", css_color("#202020"));
        let palette_button = self.read_palette_color(object, "button", css_color("#e8e8e8"));
        let palette_button_text =
            self.read_palette_color(object, "buttonText", css_color("#202020"));
        let palette_highlighted_text =
            self.read_palette_color(object, "highlightedText", css_color("#ffffff"));
        let palette_mid = self.read_palette_color(object, "mid", css_color("#a0a0a0"));
        let palette_dark = self.read_palette_color(object, "dark", css_color("#808080"));
        let mut text_style = self.read_text_style(object);
        if text_style.font_size <= 0.0 {
            text_style.font_size = 13.0;
        }
        let custom_bg = self.read_object_property(object, "background");
        let custom_content = self.read_object_property(object, "contentItem");
        let synth_text = custom_content.is_none();
        let custom_border = self.read_border(object);
        let explicit_color = self.read_optional_color(object, "color");
        let default_radius = match type_name {
            "RoundButton" => (w.min(h) * 0.5).max(0.0),
            "Button" | "ToolButton" | "TextField" | "TextArea" | "ComboBox" | "DialogButton" => 4.0,
            "ItemDelegate" | "TabButton" | "MenuItem" => 2.0,
            "Popup" | "Dialog" | "Menu" | "Drawer" | "ToolTip" => 5.0,
            "Frame" | "GroupBox" | "Pane" | "Page" => 4.0,
            _ => 0.0,
        };
        let radius = self
            .read_number(object, "radius", default_radius as f64)
            .max(0.0) as f32;

        // Background primitive.
        if let Some(bg_id) = custom_bg {
            if let Some(bg_node) = self.push_object(Some(group), bg_id, depth + 1) {
                let zero = self
                    .scene
                    .node(bg_node)
                    .map(|n| n.size[0] <= 0.0 || n.size[1] <= 0.0)
                    .unwrap_or(false);
                if zero {
                    self.scene.set_size(bg_node, w, h);
                }
            }
        } else {
            let mut bg_spec: Option<(Color, f32, Option<Border>)> = None;
            match type_name {
                "Button" | "ToolButton" | "RoundButton" | "DelayButton" | "AbstractButton"
                | "DialogButton" | "ItemDelegate" | "TabButton" | "CheckDelegate"
                | "RadioDelegate" | "SwitchDelegate" | "SwipeDelegate" | "BasicListItem"
                | "SwipeListItem" => {
                    let mut fill = match type_name {
                        "ItemDelegate" | "BasicListItem" | "SwipeListItem" => palette_base,
                        "TabButton" => palette_window,
                        _ => palette_button,
                    };
                    if checked || highlighted || selected_tab {
                        fill = accent;
                    }
                    if pressed {
                        fill = mix_color(fill, Color::BLACK, 0.18);
                    } else if hovered {
                        fill = mix_color(fill, Color::WHITE, 0.10);
                    }
                    if flat && !pressed && !hovered && !checked && !selected_tab {
                        fill.a = 0.0;
                    }
                    if !enabled {
                        fill.a *= 0.5;
                    }
                    let border = custom_border.or_else(|| {
                        if active_focus && fill.a > 0.0 {
                            Some(Border::new(1.0, accent))
                        } else {
                            None
                        }
                    });
                    bg_spec = Some((fill, radius, border));
                }
                "CheckBox" | "RadioButton" | "Switch" => {
                    if let Some(color) = explicit_color {
                        bg_spec = Some((color, radius, custom_border));
                    } else if checked || pressed || hovered {
                        let mut fill = accent;
                        fill.a = if pressed {
                            0.16
                        } else if checked {
                            0.10
                        } else {
                            0.06
                        };
                        if !enabled {
                            fill.a *= 0.5;
                        }
                        bg_spec = Some((fill, radius, None));
                    }
                }
                "TextField" | "TextArea" => {
                    let fill = explicit_color.unwrap_or(palette_base);
                    let border = custom_border.or_else(|| {
                        if active_focus {
                            Some(Border::new(2.0, accent))
                        } else {
                            Some(Border::new(1.0, palette_mid))
                        }
                    });
                    bg_spec = Some((
                        if enabled { fill } else { fade(fill, 0.55) },
                        radius,
                        border,
                    ));
                }
                "ComboBox" => {
                    let fill = explicit_color.unwrap_or(palette_button);
                    let border = custom_border.or_else(|| {
                        if active_focus {
                            Some(Border::new(1.0, accent))
                        } else {
                            Some(Border::new(1.0, palette_mid))
                        }
                    });
                    bg_spec = Some((fill, radius, border));
                }
                "Slider" | "ProgressBar" | "BusyIndicator" | "PageIndicator" | "ScrollBar"
                | "TabBar" | "FormLayout" | "ScrollView" | "Container" | "DialogButtonBox"
                | "Control" => {
                    if let Some(color) = explicit_color {
                        if color.a > 0.0 {
                            bg_spec = Some((color, radius, custom_border));
                        }
                    }
                }
                "Pane" | "Page" | "ScrollablePage" | "ToolBar" | "Header" | "Footer"
                | "ApplicationHeader" | "HeaderView" => {
                    let fill = explicit_color.unwrap_or(palette_window);
                    let border = custom_border;
                    if fill.a > 0.0 || border.is_some() {
                        bg_spec = Some((fill, radius, border));
                    }
                }
                "Frame" | "GroupBox" => {
                    let fill = explicit_color.unwrap_or(palette_window);
                    let border = custom_border.or(Some(Border::new(1.0, palette_mid)));
                    bg_spec = Some((fill, radius, border));
                }
                "Popup" | "Drawer" => {
                    let fill = explicit_color.unwrap_or(palette_window);
                    let border = custom_border.or(Some(Border::new(1.0, palette_mid)));
                    bg_spec = Some((fill, radius, border));
                }
                "Dialog" => {
                    let fill = explicit_color.unwrap_or(palette_window);
                    let border = custom_border.or(Some(Border::new(1.0, palette_dark)));
                    bg_spec = Some((fill, radius, border));
                }
                "Menu" => {
                    let fill = explicit_color.unwrap_or(palette_base);
                    let border = custom_border.or(Some(Border::new(1.0, palette_mid)));
                    bg_spec = Some((fill, radius, border));
                }
                "ToolTip" => {
                    let fill = explicit_color.unwrap_or(palette_window);
                    let border = custom_border.or(Some(Border::new(1.0, palette_mid)));
                    bg_spec = Some((fill, radius, border));
                }
                "MenuItem" => {
                    if highlighted {
                        bg_spec = Some((accent, radius, None));
                    } else if let Some(color) = explicit_color {
                        bg_spec = Some((color, radius, None));
                    }
                }
                _ => {}
            }
            if let Some((color, radius, border)) = bg_spec {
                if color.a > 0.0 || border.is_some() {
                    self.push_rect_node(group, 0.0, 0.0, w, h, color, radius, border, None);
                }
            }
        }

        let (pad_l, pad_r, pad_t, pad_b) = match type_name {
            "ItemDelegate" | "MenuItem" => self.read_padding(object, 6.0),
            "TabButton" => self.read_padding(object, 6.0),
            "TextField" | "TextArea" => self.read_padding(object, 8.0),
            "Button" | "ToolButton" | "RoundButton" | "DialogButton" => {
                self.read_padding(object, 6.0)
            }
            _ => self.read_padding(object, 4.0),
        };
        let icon_size = self.read_number(object, "iconSize", 0.0).max(0.0) as f32;

        match type_name {
            "Button" | "ToolButton" | "RoundButton" | "DelayButton" | "AbstractButton"
            | "DialogButton" | "ItemDelegate" | "CheckDelegate" | "RadioDelegate"
            | "SwitchDelegate" | "SwipeDelegate" | "BasicListItem" | "SwipeListItem" => {
                let mut text_color = if checked || highlighted {
                    palette_highlighted_text
                } else {
                    palette_button_text
                };
                if type_name == "ItemDelegate"
                    || type_name == "BasicListItem"
                    || type_name == "SwipeListItem"
                {
                    text_color = if highlighted {
                        palette_highlighted_text
                    } else {
                        palette_text
                    };
                }
                if !enabled {
                    text_color.a *= 0.6;
                }
                let text = self.read_string(object, "text", "");
                let mut cursor = pad_l;
                if icon_size > 0.0 || type_name == "ItemDelegate" || type_name == "BasicListItem" {
                    if let Some(source) = self.read_icon_source(object, &["icon"], 16.0) {
                        let size = if icon_size > 0.0 { icon_size } else { 16.0 };
                        let icon = self.scene.push_node(
                            Some(group),
                            NodeKind::Image {
                                source,
                                fit: ImageFit::Contain,
                            },
                        );
                        self.scene.set_size(icon, size, size);
                        self.scene
                            .set_translation(icon, cursor, ((h - size) * 0.5).max(pad_t));
                        cursor += size + 6.0;
                    }
                }
                if synth_text && !text.is_empty() {
                    text_style.horizontal_alignment = if type_name == "ItemDelegate"
                        || type_name == "BasicListItem"
                        || type_name == "SwipeListItem"
                    {
                        HorizontalAlignment::Left
                    } else {
                        HorizontalAlignment::Center
                    };
                    text_style.vertical_alignment = VerticalAlignment::Center;
                    let tx = if type_name == "ItemDelegate"
                        || type_name == "BasicListItem"
                        || type_name == "SwipeListItem"
                    {
                        cursor
                    } else {
                        pad_l
                    };
                    self.push_text_node(
                        group,
                        tx,
                        pad_t,
                        (w - tx - pad_r).max(0.0),
                        (h - pad_t - pad_b).max(0.0),
                        &text,
                        text_style,
                        text_color,
                    );
                }
                if type_name == "DelayButton" {
                    let frac = self.read_number(object, "progress", 0.0).clamp(0.0, 1.0) as f32;
                    self.push_rect_node(
                        group,
                        0.0,
                        h - 2.0,
                        w * frac,
                        2.0,
                        accent,
                        0.0,
                        None,
                        None,
                    );
                }
            }
            "TabButton" => {
                let mut text_color = if selected_tab || checked {
                    palette_text
                } else {
                    palette_button_text
                };
                if !enabled {
                    text_color.a *= 0.6;
                }
                if selected_tab || checked {
                    self.push_rect_node(
                        group,
                        pad_l,
                        (h - 2.0).max(0.0),
                        (w - pad_l - pad_r).max(0.0),
                        2.0,
                        accent,
                        1.0,
                        None,
                        None,
                    );
                }
                let text = self.read_string(object, "text", "");
                if synth_text && !text.is_empty() {
                    text_style.horizontal_alignment = HorizontalAlignment::Center;
                    text_style.vertical_alignment = VerticalAlignment::Center;
                    self.push_text_node(
                        group,
                        pad_l,
                        pad_t,
                        (w - pad_l - pad_r).max(0.0),
                        (h - pad_t - pad_b).max(0.0),
                        &text,
                        text_style,
                        text_color,
                    );
                }
            }
            "CheckBox" | "RadioButton" | "Switch" => {
                let text = self.read_string(object, "text", "");
                let mut text_color = palette_text;
                if !enabled {
                    text_color.a *= 0.6;
                }
                let indicator_color = if !enabled { fade(accent, 0.5) } else { accent };
                let track_size = (h * 0.55).clamp(14.0, 24.0);
                let (_indicator_x, indicator_size, text_x) = if type_name == "Switch" {
                    let track_w = (h * 1.65).clamp(30.0, (w * 0.5).max(30.0));
                    let track_x = pad_l;
                    let track_y = ((h - track_size) * 0.5).max(0.0);
                    let pos = self
                        .read_number(object, "visualPosition", if checked { 1.0 } else { 0.0 })
                        .clamp(0.0, 1.0) as f32;
                    let pos = if checked && pos <= 0.0 { 1.0 } else { pos };
                    let track_fill = if checked || pos > 0.5 {
                        indicator_color
                    } else {
                        mix_color(palette_mid, palette_window, 0.35)
                    };
                    self.push_rect_node(
                        group,
                        track_x,
                        track_y,
                        track_w,
                        track_size,
                        track_fill,
                        track_size * 0.5,
                        None,
                        None,
                    );
                    let thumb = (track_size - 4.0).max(6.0);
                    let thumb_x = track_x + 2.0 + (track_w - thumb - 4.0) * pos;
                    self.push_rect_node(
                        group,
                        thumb_x,
                        track_y + 2.0,
                        thumb,
                        thumb,
                        palette_base,
                        thumb * 0.5,
                        None,
                        None,
                    );
                    (track_x, track_w, track_x + track_w + 6.0)
                } else if type_name == "RadioButton" {
                    let size = 18.0f32.min(h.max(8.0)).max(8.0);
                    let x = pad_l;
                    let y = ((h - size) * 0.5).max(0.0);
                    let border = Border::new(
                        1.5,
                        if checked {
                            indicator_color
                        } else {
                            palette_mid
                        },
                    );
                    self.push_rect_node(
                        group,
                        x,
                        y,
                        size,
                        size,
                        palette_base,
                        size * 0.5,
                        Some(border),
                        None,
                    );
                    if checked {
                        let dot = size * 0.5;
                        self.push_rect_node(
                            group,
                            x + (size - dot) * 0.5,
                            y + (size - dot) * 0.5,
                            dot,
                            dot,
                            indicator_color,
                            dot * 0.5,
                            None,
                            None,
                        );
                    }
                    (x, size, x + size + 6.0)
                } else {
                    let size = 18.0f32.min(h.max(8.0)).max(8.0);
                    let x = pad_l;
                    let y = ((h - size) * 0.5).max(0.0);
                    let fill = if checked {
                        indicator_color
                    } else {
                        palette_base
                    };
                    let border = Border::new(
                        1.0,
                        if checked {
                            indicator_color
                        } else {
                            palette_mid
                        },
                    );
                    self.push_rect_node(group, x, y, size, size, fill, 2.0, Some(border), None);
                    if checked {
                        let stroke = Stroke::new(2.0, palette_highlighted_text)
                            .cap(LineCap::Round)
                            .join(LineJoin::Round);
                        let path = ShapePath::new([x + size * 0.22, y + size * 0.52])
                            .line_to([x + size * 0.42, y + size * 0.72])
                            .line_to([x + size * 0.78, y + size * 0.28])
                            .stroke(stroke);
                        self.push_shape_node(group, 0.0, 0.0, w, h, vec![path]);
                    }
                    (x, size, x + size + 6.0)
                };
                let _ = indicator_size;
                if synth_text && !text.is_empty() {
                    text_style.horizontal_alignment = HorizontalAlignment::Left;
                    text_style.vertical_alignment = VerticalAlignment::Center;
                    self.push_text_node(
                        group,
                        text_x,
                        0.0,
                        (w - text_x - pad_r).max(0.0),
                        h,
                        &text,
                        text_style,
                        text_color,
                    );
                }
            }
            "Slider" => {
                let from = self.read_number(object, "from", 0.0);
                let to = self.read_number(object, "to", 1.0);
                let value = self.read_number(object, "value", from);
                let denominator = to - from;
                let mut frac = if denominator.abs() < 1e-9 {
                    0.0
                } else {
                    ((value - from) / denominator).clamp(0.0, 1.0) as f32
                };
                if self.read_bool(object, "invertable", false) {
                    frac = 1.0 - frac;
                }
                let vertical = self.read_number(object, "orientation", 1.0).round() as i64 == 2;
                let groove = 4.0f32;
                let color = if enabled { accent } else { fade(accent, 0.5) };
                if vertical {
                    let x = (w - groove) * 0.5;
                    self.push_rect_node(
                        group,
                        x,
                        0.0,
                        groove,
                        h,
                        mix_color(palette_mid, palette_window, 0.4),
                        groove * 0.5,
                        None,
                        None,
                    );
                    let filled = h * frac.max(0.0);
                    self.push_rect_node(
                        group,
                        x,
                        h - filled,
                        groove,
                        filled,
                        color,
                        groove * 0.5,
                        None,
                        None,
                    );
                    let handle = (w.min(h) * 0.35).clamp(5.0, 10.0);
                    let hy = (h - handle) * (1.0 - frac).clamp(0.0, 1.0);
                    self.push_rect_node(
                        group,
                        (w - handle) * 0.5,
                        hy,
                        handle,
                        handle,
                        palette_base,
                        handle * 0.5,
                        Some(Border::new(1.0, color)),
                        None,
                    );
                } else {
                    let y = (h - groove) * 0.5;
                    self.push_rect_node(
                        group,
                        0.0,
                        y,
                        w,
                        groove,
                        mix_color(palette_mid, palette_window, 0.4),
                        groove * 0.5,
                        None,
                        None,
                    );
                    let filled = w * frac.max(0.0);
                    self.push_rect_node(
                        group,
                        0.0,
                        y,
                        filled,
                        groove,
                        color,
                        groove * 0.5,
                        None,
                        None,
                    );
                    let handle = (w.min(h) * 0.55).clamp(8.0, 16.0);
                    let hx = (w - handle) * frac.clamp(0.0, 1.0);
                    self.push_rect_node(
                        group,
                        hx,
                        (h - handle) * 0.5,
                        handle,
                        handle,
                        palette_base,
                        handle * 0.5,
                        Some(Border::new(1.0, color)),
                        None,
                    );
                }
            }
            "RangeSlider" => {
                let first = self.read_number(object, "first", 0.0);
                let second = self.read_number(object, "second", 0.0);
                let from = self.read_number(object, "from", 0.0);
                let to = self.read_number(object, "to", 1.0);
                let denominator = (to - from).max(1e-6);
                let a = ((first - from) / denominator).clamp(0.0, 1.0) as f32;
                let b = ((second - from) / denominator).clamp(0.0, 1.0) as f32;
                let (lo, hi) = (a.min(b), a.max(b));
                let y = (h - 4.0) * 0.5;
                self.push_rect_node(
                    group,
                    0.0,
                    y,
                    w,
                    4.0,
                    mix_color(palette_mid, palette_window, 0.4),
                    2.0,
                    None,
                    None,
                );
                self.push_rect_node(
                    group,
                    w * lo,
                    y,
                    w * (hi - lo),
                    4.0,
                    accent,
                    2.0,
                    None,
                    None,
                );
                let handle = (w.min(h) * 0.55).clamp(8.0, 16.0);
                for pos in [lo, hi] {
                    self.push_rect_node(
                        group,
                        (w - handle) * pos,
                        (h - handle) * 0.5,
                        handle,
                        handle,
                        palette_base,
                        handle * 0.5,
                        Some(Border::new(1.0, accent)),
                        None,
                    );
                }
            }
            "ProgressBar" => {
                let from = self.read_number(object, "from", 0.0);
                let to = self.read_number(object, "to", 1.0);
                let value = self.read_number(object, "value", from);
                let denominator = to - from;
                let mut frac = if denominator.abs() < 1e-9 {
                    0.0
                } else {
                    ((value - from) / denominator).clamp(0.0, 1.0) as f32
                };
                if self.read_bool(object, "reverse", false) {
                    frac = 1.0 - frac;
                }
                let vertical = self.read_number(object, "orientation", 1.0).round() as i64 == 2;
                let indeterminate = self.read_bool(object, "indeterminate", false);
                let track = mix_color(palette_mid, palette_window, 0.45);
                if vertical {
                    let bx = (w - 6.0).max(0.0) * 0.5;
                    self.push_rect_node(group, bx, 0.0, (w).min(6.0), h, track, 3.0, None, None);
                    if indeterminate {
                        self.push_rect_node(
                            group,
                            bx,
                            h * 0.35,
                            w.min(6.0),
                            h * 0.3,
                            accent,
                            3.0,
                            None,
                            None,
                        );
                    } else {
                        self.push_rect_node(
                            group,
                            bx,
                            h * (1.0 - frac),
                            w.min(6.0),
                            h * frac,
                            accent,
                            3.0,
                            None,
                            None,
                        );
                    }
                } else {
                    let th = h.min(6.0).max(2.0);
                    let by = (h - th) * 0.5;
                    self.push_rect_node(group, 0.0, by, w, th, track, th * 0.5, None, None);
                    if indeterminate {
                        self.push_rect_node(
                            group,
                            w * 0.35,
                            by,
                            w * 0.3,
                            th,
                            accent,
                            th * 0.5,
                            None,
                            None,
                        );
                    } else {
                        self.push_rect_node(
                            group,
                            if self.read_bool(object, "reverse", false) {
                                w * (1.0 - frac)
                            } else {
                                0.0
                            },
                            by,
                            w * frac,
                            th,
                            accent,
                            th * 0.5,
                            None,
                            None,
                        );
                    }
                }
            }
            "BusyIndicator" => {
                let size = w.min(h).max(4.0);
                let r = (size * 0.5 - 3.0).max(1.0);
                let cx = w * 0.5;
                let cy = h * 0.5;
                let mut path = ShapePath::new([cx + r, cy]);
                path.commands.push(PathCommand::AngleArc {
                    center: [cx, cy],
                    rx: r,
                    ry: r,
                    start_deg: -90.0,
                    sweep_deg: 270.0,
                });
                path.stroke = Some(Stroke::new(3.0, accent).cap(LineCap::Round));
                self.push_shape_node(group, 0.0, 0.0, w, h, vec![path]);
            }
            "ScrollBar" => {
                let position = self.read_number(object, "position", 0.0).clamp(0.0, 1.0) as f32;
                let size = self.read_number(object, "size", 0.0).clamp(0.0, 1.0) as f32;
                let size = if size <= 0.0 { 0.2 } else { size.min(1.0) };
                let vertical = self.read_number(object, "orientation", 1.0).round() as i64 == 2;
                let track = mix_color(palette_mid, palette_window, 0.55);
                self.push_rect_node(group, 0.0, 0.0, w, h, track, 3.0, None, None);
                let pos = (position * (1.0 - size).max(0.0)).clamp(0.0, 1.0);
                if vertical {
                    let hh = (h * size).max(4.0).min(h);
                    let hy = (h - hh) * pos;
                    self.push_rect_node(group, 0.0, hy, w, hh, accent, 3.0, None, None);
                } else {
                    let hw = (w * size).max(4.0).min(w);
                    let hx = (w - hw) * pos;
                    self.push_rect_node(group, hx, 0.0, hw, h, accent, 3.0, None, None);
                }
            }
            "TextField" | "TextArea" => {
                let text = self.read_string(object, "displayText", "");
                let text = if text.is_empty() {
                    self.read_string(object, "text", "")
                } else {
                    text
                };
                let placeholder = self.read_string(object, "placeholderText", "");
                let (content, color) = if text.is_empty() && !placeholder.is_empty() {
                    (
                        placeholder,
                        self.read_optional_color(object, "placeholderTextColor")
                            .unwrap_or(palette_mid),
                    )
                } else {
                    (text, self.read_color(object, "color", palette_text))
                };
                text_style.horizontal_alignment =
                    match self.read_number(object, "horizontalAlignment", 0.0).round() as i64 {
                        v if v & 4 != 0 => HorizontalAlignment::Center,
                        v if v & 2 != 0 => HorizontalAlignment::Right,
                        _ => HorizontalAlignment::Left,
                    };
                text_style.vertical_alignment = if type_name == "TextArea" {
                    VerticalAlignment::Top
                } else {
                    VerticalAlignment::Center
                };
                if !synth_text {
                    // Custom contentItem renders the text.
                } else if !content.is_empty() {
                    self.push_text_node(
                        group,
                        pad_l,
                        pad_t,
                        (w - pad_l - pad_r).max(0.0),
                        (h - pad_t - pad_b).max(0.0),
                        &content,
                        text_style,
                        if enabled { color } else { fade(color, 0.6) },
                    );
                }
                if type_name == "TextArea" {
                    self.scene.set_clip(group, Some(ClipRect::full(w, h)));
                }
            }
            "ComboBox" => {
                let text = self.read_string(object, "displayText", "");
                let text = if text.is_empty() {
                    self.read_string(object, "currentText", "")
                } else {
                    text
                };
                let color = if enabled {
                    palette_button_text
                } else {
                    fade(palette_button_text, 0.6)
                };
                if synth_text && !text.is_empty() {
                    text_style.horizontal_alignment = HorizontalAlignment::Left;
                    text_style.vertical_alignment = VerticalAlignment::Center;
                    self.push_text_node(
                        group,
                        pad_l,
                        pad_t,
                        (w - pad_l - pad_r - 18.0).max(0.0),
                        (h - pad_t - pad_b).max(0.0),
                        &text,
                        text_style,
                        color,
                    );
                }
                let arrow_w = 8.0f32;
                let arrow_h = 5.0f32;
                let ax = (w - pad_r - arrow_w - 2.0).max(0.0);
                let ay = (h - arrow_h) * 0.5;
                let path = ShapePath::new([ax, ay])
                    .line_to([ax + arrow_w, ay])
                    .line_to([ax + arrow_w * 0.5, ay + arrow_h])
                    .close()
                    .fill(palette_button_text);
                self.push_shape_node(group, 0.0, 0.0, w, h, vec![path]);
            }
            "PageIndicator" => {
                let count = self.read_number(object, "count", 0.0).round().max(0.0) as usize;
                let current = self.read_number(object, "currentIndex", 0.0).round() as i64;
                let dot = 7.0f32.min(h.max(4.0)).max(4.0);
                let gap = 4.0f32;
                let total = count as f32 * dot + count.saturating_sub(1) as f32 * gap;
                let start = ((w - total) * 0.5).max(0.0);
                for idx in 0..count {
                    let color = if idx as i64 == current {
                        accent
                    } else {
                        palette_mid
                    };
                    self.push_rect_node(
                        group,
                        start + idx as f32 * (dot + gap),
                        (h - dot) * 0.5,
                        dot,
                        dot,
                        color,
                        dot * 0.5,
                        None,
                        None,
                    );
                }
            }
            "MenuItem" => {
                let text = self.read_string(object, "text", "");
                let highlighted = self.read_bool(object, "highlighted", false);
                let checked = self.read_bool(object, "checked", false);
                let color = if highlighted {
                    palette_highlighted_text
                } else if enabled {
                    palette_text
                } else {
                    fade(palette_text, 0.5)
                };
                if checked {
                    let stroke = Stroke::new(1.6, accent);
                    let path = ShapePath::new([pad_l + 2.0, h * 0.5])
                        .line_to([pad_l + 6.0, h * 0.5 + 4.0])
                        .line_to([pad_l + 12.0, h * 0.5 - 4.0])
                        .stroke(stroke);
                    self.push_shape_node(group, 0.0, 0.0, w, h, vec![path]);
                }
                if !text.is_empty() {
                    text_style.horizontal_alignment = HorizontalAlignment::Left;
                    text_style.vertical_alignment = VerticalAlignment::Center;
                    self.push_text_node(
                        group,
                        pad_l + if checked { 16.0 } else { 0.0 },
                        pad_t,
                        (w - pad_l - pad_r).max(0.0),
                        (h - pad_t - pad_b).max(0.0),
                        &text,
                        text_style,
                        color,
                    );
                }
            }
            "MenuSeparator" => {
                let mid = palette_mid;
                self.push_rect_node(group, 0.0, (h * 0.5).max(0.0), w, 1.0, mid, 0.0, None, None);
            }
            "Dialog" | "Popup" => {
                let title = self.read_string(object, "title", "");
                if synth_text && !title.is_empty() && w > 0.0 && h > 0.0 {
                    text_style.horizontal_alignment = HorizontalAlignment::Left;
                    text_style.vertical_alignment = VerticalAlignment::Top;
                    text_style.weight = 600;
                    let title_h = (h * 0.22).clamp(24.0, 44.0);
                    self.push_text_node(
                        group,
                        12.0,
                        8.0,
                        (w - 24.0).max(0.0),
                        (title_h - 8.0).max(0.0),
                        &title,
                        text_style,
                        palette_window_text,
                    );
                }
            }
            "ToolTip" => {
                let text = self.read_string(object, "text", "");
                if synth_text && !text.is_empty() {
                    text_style.horizontal_alignment = HorizontalAlignment::Center;
                    text_style.vertical_alignment = VerticalAlignment::Center;
                    self.push_text_node(
                        group,
                        6.0,
                        4.0,
                        (w - 12.0).max(0.0),
                        (h - 8.0).max(0.0),
                        &text,
                        text_style,
                        palette_window_text,
                    );
                }
            }
            "Header" | "Footer" | "ApplicationHeader" | "ToolBar" => {
                let title = self.read_string(object, "title", "");
                if synth_text && !title.is_empty() {
                    text_style.horizontal_alignment = HorizontalAlignment::Left;
                    text_style.vertical_alignment = VerticalAlignment::Center;
                    text_style.weight = 600;
                    self.push_text_node(
                        group,
                        pad_l,
                        pad_t,
                        (w - pad_l - pad_r).max(0.0),
                        (h - pad_t - pad_b).max(0.0),
                        &title,
                        text_style,
                        palette_window_text,
                    );
                }
            }
            _ => {}
        }

        let children: Vec<ObjectId> = self.engine.children(object).to_vec();
        for child in children {
            if Some(child) == custom_bg {
                continue;
            }
            let is_content = Some(child) == custom_content;
            if let Some(node) = self.push_object(Some(group), child, depth + 1) {
                if is_content {
                    let zero = self
                        .scene
                        .node(node)
                        .map(|n| n.size[0] <= 0.0 || n.size[1] <= 0.0)
                        .unwrap_or(false);
                    if zero {
                        self.scene.set_size(node, w, h);
                    }
                }
            }
        }
        group
    }

    fn node_kind(&mut self, object: ObjectId, type_name: &str, depth: usize) -> NodeKind {
        match type_name {
            "Rectangle" => {
                let width = self.read_number(object, "width", 0.0).max(0.0) as f32;
                let height = self.read_number(object, "height", 0.0).max(0.0) as f32;
                let color = self.read_color(object, "color", Color::WHITE);
                let radius = self.read_number(object, "radius", 0.0).max(0.0) as f32;
                let border = self.read_border(object);
                let gradient = self.read_gradient_property(object, "gradient", width, height);
                NodeKind::Rect {
                    color,
                    radius,
                    border,
                    gradient,
                }
            }
            "Text" | "Label" | "TextField" | "TextArea" | "Heading" | "Title" | "Subtitle" => {
                let text = self.read_string(object, "text", "");
                let color = self.read_color(object, "color", Color::BLACK);
                NodeKind::Text {
                    text,
                    style: self.read_text_style(object),
                    color,
                }
            }
            "Image" => {
                let source = self.read_string(object, "source", "");
                NodeKind::Image {
                    source: ImageSource::from_path(resolve_image_path(
                        &source,
                        self.base_dir.as_deref(),
                    )),
                    fit: self.read_fill_mode(object),
                }
            }
            "AnimatedImage" => {
                let source = self.read_string(object, "source", "");
                let fit = self.read_fill_mode(object);
                if let Some((frame, sequence)) = self.live_frame_for(object) {
                    NodeKind::Video {
                        key: source,
                        frame: Some(frame),
                        sequence,
                        fit,
                    }
                } else if let Some((frame, sequence)) = self.video_frames.get(&source).cloned() {
                    NodeKind::Video {
                        key: source,
                        frame: Some(frame),
                        sequence,
                        fit,
                    }
                } else {
                    NodeKind::Image {
                        source: ImageSource::from_path(resolve_image_path(
                            &source,
                            self.base_dir.as_deref(),
                        )),
                        fit,
                    }
                }
            }
            "Video" => {
                let source = self.read_string(object, "source", "");
                let key = if source.is_empty() {
                    format!("video:{object}")
                } else {
                    source.clone()
                };
                let fit = self.read_fill_mode(object);
                let (frame, sequence) = if let Some(live) = self.live_frame_for(object) {
                    (Some(live.0), live.1)
                } else {
                    let lookup = if source.is_empty() { &key } else { &source };
                    match self.video_frames.get(lookup) {
                        Some((frame, sequence)) => (Some(frame.clone()), *sequence),
                        None => (None, 0),
                    }
                };
                NodeKind::Video {
                    key,
                    frame,
                    sequence,
                    fit,
                }
            }
            "VideoOutput" | "VideoFrameRelay" => {
                let source = self.read_string(object, "source", "");
                let prefix = if type_name == "VideoFrameRelay" {
                    "video-relay"
                } else {
                    "video-output"
                };
                let key = if source.is_empty() {
                    format!("{prefix}:{object}")
                } else {
                    source.clone()
                };
                let fit = self.read_fill_mode(object);
                let (frame, sequence) = if let Some(live) = self.live_frame_for(object) {
                    (Some(live.0), live.1)
                } else {
                    let lookup = if source.is_empty() { &key } else { &source };
                    match self.video_frames.get(lookup) {
                        Some((frame, sequence)) => (Some(frame.clone()), *sequence),
                        None => (None, 0),
                    }
                };
                NodeKind::Video {
                    key,
                    frame,
                    sequence,
                    fit,
                }
            }
            "ShaderEffect" => self.read_shader_effect(object, depth),
            "Shape" => {
                let mut width = self.read_number(object, "width", 0.0).max(0.0) as f32;
                if width <= 0.0 {
                    width = self.read_number(object, "implicitWidth", 0.0).max(0.0) as f32;
                }
                let mut height = self.read_number(object, "height", 0.0).max(0.0) as f32;
                if height <= 0.0 {
                    height = self.read_number(object, "implicitHeight", 0.0).max(0.0) as f32;
                }
                let paths = self.read_shape_paths(object, width, height);
                NodeKind::Shape { paths }
            }
            _ => NodeKind::Group,
        }
    }

    fn read_shader_effect(&mut self, object: ObjectId, depth: usize) -> NodeKind {
        let wgsl_prop = self.read_string(object, "wgsl", "");
        let shader_source = self.read_string(object, "shaderSource", "");
        let fragment = self.read_string(object, "fragmentShader", "");
        let vertex = self.read_string(object, "vertexShader", "");
        let glsl_source = if !fragment.trim().is_empty() {
            fragment.clone()
        } else if !shader_source.trim().is_empty() && looks_like_glsl(&shader_source) {
            shader_source.clone()
        } else {
            String::new()
        };
        if !glsl_source.trim().is_empty() {
            if looks_like_glsl(&glsl_source) {
                if !vertex.trim().is_empty() {
                    self.diagnostics.push(format!(
                        "ShaderEffect {object}: custom GLSL vertexShader is ignored by the fragment fallback; using the standard quad vertex shader"
                    ));
                }
                match translate_glsl_fragment(&glsl_source) {
                    Ok(translated) => {
                        let uniforms =
                            self.read_shader_uniforms_named(object, &translated.uniforms);
                        let mut textures = Vec::new();
                        for sampler in &translated.texture_samplers {
                            if let Some(binding) =
                                self.read_shader_sampler_binding(object, sampler, depth)
                            {
                                textures.push(binding);
                            } else {
                                textures.push(ShaderTextureBinding {
                                    name: sampler.clone(),
                                    source: ShaderTextureSource::Image(ImageSource::from_bytes(
                                        "kani-default-white",
                                        vec![255, 255, 255, 255],
                                    )),
                                });
                            }
                        }
                        self.pending_shader_textures = textures;
                        return NodeKind::Shader {
                            wgsl: translated.wgsl,
                            uniforms,
                        };
                    }
                    Err(err) => {
                        self.diagnostics.push(format!(
                            "ShaderEffect {object}: GLSL translation failed: {err}"
                        ));
                        return NodeKind::Group;
                    }
                }
            }
            // A .qsb path or other non-GLSL placeholder is reported clearly.
            self.diagnostics.push(format!(
                "ShaderEffect {object}: GLSL/QSB shaders (vertex '{vertex}', fragment '{fragment}') are not supported; provide WGSL via wgsl or shaderSource, or a supported GLSL fragment shader"
            ));
            return NodeKind::Group;
        }
        let wgsl_source = if !wgsl_prop.trim().is_empty() {
            wgsl_prop
        } else if !shader_source.trim().is_empty() {
            if looks_like_glsl(&shader_source) {
                self.diagnostics.push(format!(
                    "ShaderEffect {object}: GLSL shaderSource could not be translated"
                ));
                return NodeKind::Group;
            }
            shader_source.clone()
        } else {
            String::new()
        };
        if wgsl_source.trim().is_empty() {
            if !fragment.trim().is_empty()
                || !vertex.trim().is_empty()
                || !shader_source.trim().is_empty()
            {
                self.diagnostics.push(format!(
                    "ShaderEffect {object}: GLSL/QSB shaders (vertex '{vertex}', fragment '{fragment}') are not supported; provide WGSL via wgsl or shaderSource, or a supported GLSL fragment shader"
                ));
            }
            return NodeKind::Group;
        }
        if let Err(err) = validate_user_shader(&wgsl_source) {
            self.diagnostics.push(format!(
                "ShaderEffect {object}: invalid WGSL user shader: {err}"
            ));
        }
        // WGSL shaders bind sampler2D properties declared as object-typed
        // QML properties in declaration order.
        let mut textures = Vec::new();
        if let Some(obj) = self.engine.object(object) {
            let props: Vec<(String, QmlValue)> = obj
                .properties
                .iter()
                .map(|p| (p.name.clone(), p.value.clone()))
                .collect();
            for (name, _) in props {
                if name.starts_with("__") {
                    continue;
                }
                match self.engine.get_property(object, &name) {
                    Ok(QmlValue::Object(source)) => {
                        if let Some(binding) =
                            self.shader_texture_from_object(object, &name, source, depth)
                        {
                            textures.push(binding);
                        }
                    }
                    Ok(QmlValue::String(text))
                        if !text.trim().is_empty()
                            && matches!(
                                name.as_str(),
                                "source" | "texture" | "image" | "textureSource"
                            ) =>
                    {
                        textures.push(ShaderTextureBinding {
                            name,
                            source: ShaderTextureSource::Image(ImageSource::from_path(
                                resolve_image_path(&text, self.base_dir.as_deref()),
                            )),
                        });
                    }
                    _ => {}
                }
            }
        }
        self.pending_shader_textures = textures;
        NodeKind::Shader {
            wgsl: wgsl_source,
            uniforms: self.read_shader_uniforms(object),
        }
    }

    fn read_shader_sampler_binding(
        &mut self,
        object: ObjectId,
        sampler: &str,
        depth: usize,
    ) -> Option<ShaderTextureBinding> {
        match self.engine.get_property(object, sampler).ok()? {
            QmlValue::Object(source) => {
                self.shader_texture_from_object(object, sampler, source, depth)
            }
            QmlValue::String(text) if !text.trim().is_empty() => Some(ShaderTextureBinding {
                name: sampler.to_string(),
                source: ShaderTextureSource::Image(ImageSource::from_path(resolve_image_path(
                    &text,
                    self.base_dir.as_deref(),
                ))),
            }),
            _ => None,
        }
    }

    fn read_shader_uniforms_named(
        &mut self,
        object: ObjectId,
        uniforms: &[GlslUniform],
    ) -> Vec<f32> {
        let slot_count = uniforms
            .iter()
            .filter(|u| u.kind != GlslUniformKind::Sampler2D)
            .map(|u| u.slot + 1)
            .max()
            .unwrap_or(0);
        let mut out = vec![0.0f32; slot_count * 4];
        let Some(obj) = self.engine.object(object) else {
            return out;
        };
        let prop_names: Vec<String> = obj.properties.iter().map(|p| p.name.clone()).collect();
        for uniform in uniforms {
            if uniform.kind == GlslUniformKind::Sampler2D {
                continue;
            }
            let value = self.engine.get_property(object, &uniform.name).ok();
            let mut values: Vec<f32> = Vec::new();
            match value {
                Some(QmlValue::Number(n)) => values.push(n as f32),
                Some(QmlValue::Bool(b)) => values.push(if b { 1.0 } else { 0.0 }),
                Some(QmlValue::String(text)) => {
                    if let Ok(color) = Color::parse(&text) {
                        values.extend_from_slice(&color.to_array());
                    } else {
                        for part in text.split(|c: char| c == ',' || c.is_ascii_whitespace()) {
                            if let Ok(v) = part.trim().parse::<f32>() {
                                values.push(v);
                            }
                        }
                    }
                }
                Some(QmlValue::Array(_)) => {
                    if let Some(v) = value.as_ref() {
                        flatten_numeric_value(v, &mut values);
                    }
                }
                Some(QmlValue::Map(ref map)) => {
                    let mut ordered = false;
                    if map.contains_key("x") && map.contains_key("y") {
                        let keys = ["x", "y", "z", "w", "width", "height"];
                        for key in keys {
                            if let Some(QmlValue::Number(n)) = map.get(key) {
                                values.push(*n as f32);
                            }
                        }
                        ordered = true;
                    }
                    if !ordered {
                        if let Some(v) = value.as_ref() {
                            flatten_numeric_value(v, &mut values);
                        }
                    }
                }
                Some(QmlValue::Object(id)) => {
                    let _ = prop_names.contains(&uniform.name);
                    for key in ["x", "y", "width", "height"] {
                        if let Ok(QmlValue::Number(n)) = self.engine.get_property(id, key) {
                            values.push(n as f32);
                        }
                    }
                }
                _ => {}
            }
            let slot = uniform.slot;
            let width = uniform.kind.slot_width().min(4);
            for i in 0..width {
                if let Some(v) = values.get(i) {
                    out[slot * 4 + i] = *v;
                }
            }
        }
        out
    }

    fn read_shader_uniforms(&mut self, object: ObjectId) -> Vec<f32> {
        const STANDARD: &[&str] = &[
            "x",
            "y",
            "width",
            "height",
            "implicitWidth",
            "implicitHeight",
            "z",
            "opacity",
            "visible",
            "enabled",
            "rotation",
            "scale",
            "clip",
            "antialiasing",
            "smooth",
            "transformOrigin",
            "wgsl",
            "shaderSource",
            "vertexShader",
            "fragmentShader",
            "source",
            "data",
        ];
        let Some(obj) = self.engine.object(object) else {
            return Vec::new();
        };
        let props: Vec<(String, PropertyKind, QmlValue)> = obj
            .properties
            .iter()
            .filter(|p| !STANDARD.contains(&p.name.as_str()))
            .map(|p| (p.name.clone(), p.kind, p.value.clone()))
            .collect();
        let mut uniforms = Vec::new();
        for (name, kind, fallback) in props {
            let value = self.engine.get_property(object, &name).unwrap_or(fallback);
            match value {
                QmlValue::Number(n) => uniforms.push(n as f32),
                QmlValue::Bool(b) => uniforms.push(if b { 1.0 } else { 0.0 }),
                QmlValue::String(text) if kind == PropertyKind::Color => {
                    if let Ok(color) = Color::parse(&text) {
                        uniforms.extend_from_slice(&color.to_array());
                    } else {
                        self.diagnostics.push(format!(
                            "invalid color uniform '{name}' on ShaderEffect {object}: {text:?}"
                        ));
                    }
                }
                QmlValue::Array(_) => flatten_numeric_value(&value, &mut uniforms),
                QmlValue::Map(_) => flatten_numeric_value(&value, &mut uniforms),
                _ => {}
            }
        }
        uniforms
    }

    fn read_shape_paths(
        &mut self,
        shape: ObjectId,
        shape_width: f32,
        shape_height: f32,
    ) -> Vec<ShapePath> {
        let children: Vec<ObjectId> = self.engine.children(shape).to_vec();
        let mut paths = Vec::new();
        for path_id in children {
            let Some(path_type) = self.engine.type_name(path_id).map(str::to_string) else {
                continue;
            };
            if path_type != "ShapePath" {
                continue;
            }
            let start = [
                self.read_number(path_id, "startX", 0.0) as f32,
                self.read_number(path_id, "startY", 0.0) as f32,
            ];
            let mut current = start;
            let mut commands = Vec::new();
            let path_children: Vec<ObjectId> = self.engine.children(path_id).to_vec();
            for child in path_children {
                let Some(child_type) = self.engine.type_name(child).map(str::to_string) else {
                    continue;
                };
                match child_type.as_str() {
                    "PathLine" => {
                        let p = [
                            self.read_number(child, "x", 0.0) as f32,
                            self.read_number(child, "y", 0.0) as f32,
                        ];
                        commands.push(PathCommand::LineTo(p));
                        current = p;
                    }
                    "PathMove" => {
                        let p = [
                            self.read_number(child, "x", 0.0) as f32,
                            self.read_number(child, "y", 0.0) as f32,
                        ];
                        commands.push(PathCommand::MoveTo(p));
                        current = p;
                    }
                    "PathArc" => {
                        let to = [
                            self.read_number(child, "x", 0.0) as f32,
                            self.read_number(child, "y", 0.0) as f32,
                        ];
                        let rx = self.read_number(child, "radiusX", 0.0).abs() as f32;
                        let ry = self.read_number(child, "radiusY", 0.0).abs() as f32;
                        let large_arc = self.read_bool(child, "useLargeArc", false);
                        let direction = self.read_number(child, "direction", 2.0).round() as i64;
                        let sweep = direction == 1;
                        commands.push(PathCommand::Arc {
                            to,
                            rx,
                            ry,
                            large_arc,
                            sweep,
                        });
                        current = to;
                    }
                    "PathAngleArc" => {
                        let center = [
                            self.read_number(child, "centerX", 0.0) as f32,
                            self.read_number(child, "centerY", 0.0) as f32,
                        ];
                        let rx = self.read_number(child, "radiusX", 0.0).abs() as f32;
                        let ry = self.read_number(child, "radiusY", 0.0).abs() as f32;
                        let start_deg = self.read_number(child, "startAngle", 0.0) as f32;
                        let sweep_deg = self.read_number(child, "sweepAngle", 0.0) as f32;
                        commands.push(PathCommand::AngleArc {
                            center,
                            rx,
                            ry,
                            start_deg,
                            sweep_deg,
                        });
                        let end = (start_deg + sweep_deg).to_radians();
                        current = [center[0] + rx * end.cos(), center[1] + ry * end.sin()];
                    }
                    "PathPolyline" => {
                        let points = self.read_point_list(child);
                        if let Some((first, rest)) = points.split_first() {
                            commands.push(PathCommand::MoveTo(*first));
                            current = *first;
                            for p in rest {
                                commands.push(PathCommand::LineTo(*p));
                                current = *p;
                            }
                        }
                    }
                    "PathSvg" => {
                        let data = self.read_string(child, "path", "");
                        commands.extend(kani_render::parse_svg_path(&data));
                    }
                    "PathCubic" => {
                        let c1 = [
                            self.read_number(child, "control1X", 0.0) as f32,
                            self.read_number(child, "control1Y", 0.0) as f32,
                        ];
                        let c2 = [
                            self.read_number(child, "control2X", 0.0) as f32,
                            self.read_number(child, "control2Y", 0.0) as f32,
                        ];
                        let to = [
                            self.read_number(child, "x", 0.0) as f32,
                            self.read_number(child, "y", 0.0) as f32,
                        ];
                        commands.push(PathCommand::CubicTo(c1, c2, to));
                        current = to;
                    }
                    "PathQuad" => {
                        let control = [
                            self.read_number(child, "controlX", 0.0) as f32,
                            self.read_number(child, "controlY", 0.0) as f32,
                        ];
                        let to = [
                            self.read_number(child, "x", 0.0) as f32,
                            self.read_number(child, "y", 0.0) as f32,
                        ];
                        let c1 = [
                            current[0] + 2.0 / 3.0 * (control[0] - current[0]),
                            current[1] + 2.0 / 3.0 * (control[1] - current[1]),
                        ];
                        let c2 = [
                            to[0] + 2.0 / 3.0 * (control[0] - to[0]),
                            to[1] + 2.0 / 3.0 * (control[1] - to[1]),
                        ];
                        commands.push(PathCommand::CubicTo(c1, c2, to));
                        current = to;
                    }
                    _ => {}
                }
            }
            let fill_color = self.read_color(path_id, "fillColor", Color::WHITE);
            let fill_gradient =
                self.read_gradient_property(path_id, "fillGradient", shape_width, shape_height);
            let stroke_width = self.read_number(path_id, "strokeWidth", 1.0).max(0.0) as f32;
            let stroke_color = self.read_color(path_id, "strokeColor", Color::TRANSPARENT);
            let stroke = if stroke_width > 0.0 && stroke_color.a > 0.0 {
                let cap_style = self.read_number(path_id, "capStyle", 0.0).round() as i64;
                let join_style = self.read_number(path_id, "joinStyle", 0.0).round() as i64;
                let dash_pattern = self.read_dash_pattern(path_id);
                let dash_offset = self.read_number(path_id, "dashOffset", 0.0) as f32;
                let miter_limit = self.read_number(path_id, "miterLimit", 4.0) as f32;
                let mut stroke = Stroke::new(stroke_width, stroke_color)
                    .cap(match cap_style {
                        2 => LineCap::Round,
                        1 => LineCap::Square,
                        _ => LineCap::Flat,
                    })
                    .join(match join_style {
                        2 => LineJoin::Round,
                        1 => LineJoin::Bevel,
                        _ => LineJoin::Miter,
                    })
                    .miter_limit(miter_limit);
                if !dash_pattern.is_empty() {
                    stroke = stroke.dash(&dash_pattern, dash_offset);
                }
                Some(stroke)
            } else {
                None
            };
            let fill = if fill_gradient.is_none() && fill_color.a > 0.0 {
                Some(fill_color)
            } else {
                None
            };
            // Qt's FillRule enum: OddEvenFill = 0, WindingFill = 1.
            let fill_rule = match self.read_number(path_id, "fillRule", 0.0).round() as i64 {
                0 => kani_render::FillRule::EvenOdd,
                _ => kani_render::FillRule::NonZero,
            };
            paths.push(ShapePath {
                start,
                commands,
                fill,
                fill_gradient,
                stroke,
                fill_rule,
            });
        }
        paths
    }

    fn read_dash_pattern(&mut self, object: ObjectId) -> Vec<f32> {
        let Ok(value) = self.engine.get_property(object, "dashPattern") else {
            return Vec::new();
        };
        let mut out = Vec::new();
        flatten_numeric_value(&value, &mut out);
        if out.iter().all(|v| v.is_finite() && *v >= 0.0) && out.iter().sum::<f32>() > 0.0 {
            out
        } else {
            Vec::new()
        }
    }

    fn read_point_list(&mut self, object: ObjectId) -> Vec<[f32; 2]> {
        let value = match self.engine.get_property(object, "path") {
            Ok(QmlValue::Array(items)) => items,
            _ => return Vec::new(),
        };
        let mut points = Vec::new();
        for item in value {
            if let Some(point) = self.value_to_point(&item) {
                points.push(point);
            }
        }
        points
    }

    fn value_to_point(&mut self, value: &QmlValue) -> Option<[f32; 2]> {
        match value {
            QmlValue::Array(items) if items.len() >= 2 => {
                let x = number_from_value(&items[0])?;
                let y = number_from_value(&items[1])?;
                Some([x as f32, y as f32])
            }
            QmlValue::Map(map) => {
                let x = map.get("x").and_then(number_from_value)?;
                let y = map.get("y").and_then(number_from_value)?;
                Some([x as f32, y as f32])
            }
            QmlValue::Object(id) => {
                let x = match self.engine.get_property(*id, "x") {
                    Ok(v) => number_from_value(&v)?,
                    Err(_) => return None,
                };
                let y = match self.engine.get_property(*id, "y") {
                    Ok(v) => number_from_value(&v)?,
                    Err(_) => return None,
                };
                Some([x as f32, y as f32])
            }
            _ => None,
        }
    }

    fn read_gradient_property(
        &mut self,
        object: ObjectId,
        name: &str,
        width: f32,
        height: f32,
    ) -> Option<Gradient> {
        let gradient_id = self.read_object_property(object, name)?;
        let gradient_type = self.engine.type_name(gradient_id)?.to_string();
        let stops = self.read_gradient_stops(gradient_id);
        if stops.is_empty() {
            return None;
        }
        match gradient_type.as_str() {
            "Gradient" => {
                let orientation = self.read_number(gradient_id, "orientation", 0.0).round() as i64;
                let w = if width > 0.0 { width } else { 1.0 };
                let h = if height > 0.0 { height } else { 1.0 };
                let (start, end) = if orientation == 1 {
                    ([0.0, 0.0], [w, 0.0])
                } else {
                    ([0.0, 0.0], [0.0, h])
                };
                Some(Gradient::Linear { start, end, stops })
            }
            "LinearGradient" => {
                let start = [
                    self.read_number(gradient_id, "x1", 0.0) as f32,
                    self.read_number(gradient_id, "y1", 0.0) as f32,
                ];
                let end = [
                    self.read_number(gradient_id, "x2", 0.0) as f32,
                    self.read_number(gradient_id, "y2", 0.0) as f32,
                ];
                Some(Gradient::Linear { start, end, stops })
            }
            "RadialGradient" => {
                let center = [
                    self.read_number(gradient_id, "centerX", 0.0) as f32,
                    self.read_number(gradient_id, "centerY", 0.0) as f32,
                ];
                let center_radius = self.read_number(gradient_id, "centerRadius", 0.0) as f32;
                let focal_radius = self.read_number(gradient_id, "focalRadius", 0.0) as f32;
                let radius = if center_radius > 0.0 {
                    center_radius
                } else if focal_radius > 0.0 {
                    focal_radius
                } else {
                    width.max(height).max(1.0) * 0.5
                };
                Some(Gradient::radial(center, radius, stops))
            }
            _ => None,
        }
    }

    fn read_gradient_stops(&mut self, gradient: ObjectId) -> Vec<GradientStop> {
        let children: Vec<ObjectId> = self.engine.children(gradient).to_vec();
        let mut stops = Vec::new();
        for child in children {
            if self.engine.type_name(child) != Some("GradientStop") {
                continue;
            }
            let offset = self.read_number(child, "position", 0.0) as f32;
            let color = self.read_color(child, "color", Color::BLACK);
            stops.push(GradientStop::new(offset, color));
        }
        stops
    }

    fn read_fill_mode(&mut self, object: ObjectId) -> ImageFit {
        match self.read_number(object, "fillMode", 0.0) as i64 {
            1 => ImageFit::Contain,
            2 => ImageFit::Cover,
            3 => ImageFit::Tile,
            6 => ImageFit::None,
            _ => ImageFit::Fill,
        }
    }

    fn read_effect(&mut self, object: ObjectId) -> (Effect, EffectParams) {
        let effect = Effect {
            blur_enabled: self.read_bool(object, "blurEnabled", true),
            blur: self.read_number(object, "blur", 0.0) as f32,
            blur_max: self.read_number(object, "blurMax", 32.0) as f32,
            shadow_enabled: self.read_bool(object, "shadowEnabled", false),
            shadow_color: self.read_color(object, "shadowColor", Color::BLACK),
            shadow_opacity: self.read_number(object, "shadowOpacity", 1.0) as f32,
            shadow_blur: self.read_number(object, "shadowBlur", 0.0) as f32,
            shadow_offset: [
                self.read_number(object, "shadowHorizontalOffset", 0.0) as f32,
                self.read_number(object, "shadowVerticalOffset", 0.0) as f32,
            ],
            brightness: self.read_number(object, "brightness", 0.0) as f32,
            contrast: self.read_number(object, "contrast", 0.0) as f32,
            saturation: self.read_number(object, "saturation", 1.0) as f32,
            colorization: self.read_number(object, "colorization", 0.0) as f32,
            colorization_color: self.read_color(object, "colorizationColor", Color::WHITE),
        };
        let mut params = EffectParams {
            auto_padding: self.read_bool(object, "autoPaddingEnabled", true),
            ..Default::default()
        };
        if let Some(rect) = self.read_rect_property(object, "paddingRect") {
            params.padding_rect = Some(rect);
        }
        (effect, params)
    }

    fn read_rect_property(&self, object: ObjectId, name: &str) -> Option<[f32; 4]> {
        match self.engine.get_property(object, name).ok()? {
            QmlValue::Map(map) => {
                let x = map.get("x").and_then(QmlValue::as_f64)? as f32;
                let y = map.get("y").and_then(QmlValue::as_f64)? as f32;
                let w = map.get("width").and_then(QmlValue::as_f64)? as f32;
                let h = map.get("height").and_then(QmlValue::as_f64)? as f32;
                Some([x, y, w, h])
            }
            QmlValue::Array(items) if items.len() >= 4 => Some([
                items[0].as_f64()? as f32,
                items[1].as_f64()? as f32,
                items[2].as_f64()? as f32,
                items[3].as_f64()? as f32,
            ]),
            _ => None,
        }
    }

    fn push_gfx_effect(
        &mut self,
        parent: Option<NodeId>,
        object: ObjectId,
        type_name: &str,
        depth: usize,
    ) -> NodeId {
        if matches!(
            type_name,
            "LinearGradient" | "RadialGradient" | "ConicalGradient"
        ) {
            return self.push_gfx_gradient(parent, object, type_name);
        }
        let node = self.scene.push_node(parent, NodeKind::Group);
        self.apply_common(node, object);
        let (effect, params) = self.read_gfx_effect(object, type_name, depth);
        self.scene.set_effect(node, Some(effect));
        self.scene.set_effect_params(node, Some(params));
        if type_name == "OpacityMask" {
            if let Some(mask) = self.read_gfx_mask_def(object, "maskSource") {
                self.scene.set_mask(node, Some(mask));
            }
        }
        if let Some(source) = self.read_object_property(object, "source") {
            if source != object && !self.effect_stack.contains(&source) {
                let effect_x = self.read_number(object, "x", 0.0) as f32;
                let effect_y = self.read_number(object, "y", 0.0) as f32;
                self.effect_stack.push(source);
                if let Some(clone) = self.push_object(Some(node), source, depth + 1) {
                    let source_x = self.read_number(source, "x", 0.0) as f32;
                    let source_y = self.read_number(source, "y", 0.0) as f32;
                    self.scene
                        .set_translation(clone, source_x - effect_x, source_y - effect_y);
                    self.scene.set_visible(clone, true);
                }
                self.effect_stack.pop();
            }
        }
        let children: Vec<ObjectId> = self.engine.children(object).to_vec();
        for child in children {
            if Some(child) == self.read_object_property(object, "source")
                || Some(child) == self.read_object_property(object, "maskSource")
            {
                continue;
            }
            self.push_object(Some(node), child, depth + 1);
        }
        node
    }

    fn push_gfx_gradient(
        &mut self,
        parent: Option<NodeId>,
        object: ObjectId,
        type_name: &str,
    ) -> NodeId {
        let width = {
            let w = self.read_number(object, "width", 0.0).max(0.0) as f32;
            if w > 0.0 {
                w
            } else {
                self.read_number(object, "implicitWidth", 0.0).max(0.0) as f32
            }
        };
        let height = {
            let h = self.read_number(object, "height", 0.0).max(0.0) as f32;
            if h > 0.0 {
                h
            } else {
                self.read_number(object, "implicitHeight", 0.0).max(0.0) as f32
            }
        };
        let stops = self.read_gfx_gradient_stops(object);
        let gradient = if type_name == "LinearGradient" {
            let (sx, sy, ex, ey) = if let (Some(start), Some(end)) = (
                self.read_point_property(object, "start"),
                self.read_point_property(object, "end"),
            ) {
                (start[0], start[1], end[0], end[1])
            } else {
                (
                    self.read_number(object, "x1", 0.0) as f32,
                    self.read_number(object, "y1", 0.0) as f32,
                    self.read_number(object, "x2", width as f64) as f32,
                    self.read_number(object, "y2", height as f64) as f32,
                )
            };
            Gradient::Linear {
                start: [sx, sy],
                end: [ex, ey],
                stops,
            }
        } else {
            if type_name == "ConicalGradient" {
                self.diagnostics.push(format!(
                    "ConicalGradient {object}: conical sampling is not supported; rendered as radial fallback"
                ));
            }
            let center = [
                self.read_number(object, "centerX", width as f64 * 0.5) as f32,
                self.read_number(object, "centerY", height as f64 * 0.5) as f32,
            ];
            let radius = {
                let r = self.read_number(object, "centerRadius", 0.0) as f32;
                if r > 0.0 {
                    r
                } else {
                    width.max(height).max(1.0) * 0.5
                }
            };
            Gradient::radial(center, radius, stops)
        };
        let node = self.scene.push_node(
            parent,
            NodeKind::Rect {
                color: Color::TRANSPARENT,
                radius: 0.0,
                border: None,
                gradient: Some(gradient),
            },
        );
        self.apply_common(node, object);
        self.scene.set_size(node, width, height);
        node
    }

    fn read_point_property(&mut self, object: ObjectId, name: &str) -> Option<[f32; 2]> {
        match self.engine.get_property(object, name).ok()? {
            QmlValue::Map(map) => {
                let x = map.get("x").and_then(QmlValue::as_f64)? as f32;
                let y = map.get("y").and_then(QmlValue::as_f64)? as f32;
                Some([x, y])
            }
            QmlValue::Array(items) if items.len() >= 2 => {
                Some([items[0].as_f64()? as f32, items[1].as_f64()? as f32])
            }
            _ => None,
        }
    }

    fn read_gfx_gradient_stops(&mut self, object: ObjectId) -> Vec<GradientStop> {
        let mut gradient_obj = self.read_object_property(object, "gradient");
        if gradient_obj.is_none() {
            gradient_obj = Some(object);
        }
        let gradient = gradient_obj.unwrap();
        let children: Vec<ObjectId> = self.engine.children(gradient).to_vec();
        let mut stops = Vec::new();
        for child in children {
            if self.engine.type_name(child) != Some("GradientStop") {
                continue;
            }
            let offset = self.read_number(child, "position", 0.0) as f32;
            let color = self.read_color(child, "color", Color::BLACK);
            stops.push(GradientStop::new(offset, color));
        }
        if stops.is_empty() {
            stops.push(GradientStop::new(0.0, Color::TRANSPARENT));
            stops.push(GradientStop::new(1.0, Color::WHITE));
        }
        stops
    }

    fn read_gfx_mask_def(&mut self, object: ObjectId, property: &str) -> Option<MaskDef> {
        let mask_source = self.read_object_property(object, property)?;
        if mask_source == object || self.effect_stack.contains(&mask_source) {
            self.diagnostics.push(format!(
                "{property} {object}: recursive or invalid maskSource ignored"
            ));
            return None;
        }
        let effect_x = self.read_number(object, "x", 0.0) as f32;
        let effect_y = self.read_number(object, "y", 0.0) as f32;
        let mut stack = self.effect_stack.clone();
        stack.push(mask_source);
        let mut builder = SceneBuilder {
            engine: self.engine,
            base_dir: self.base_dir,
            video_frames: self.video_frames,
            scene: Scene::new(),
            diagnostics: Vec::new(),
            layer_groups: self.layer_groups.clone(),
            effect_stack: stack,
            exclude_windows: true,
            hidden_sources: self.hidden_sources.clone(),
            allow_hidden: true,
            pending_shader_textures: Vec::new(),
        };
        if let Some(root) = builder.push_object(None, mask_source, 0) {
            let mask_local = builder
                .scene
                .node(root)
                .map(|n| n.transform.translation)
                .unwrap_or([0.0, 0.0]);
            builder
                .scene
                .set_translation(root, effect_x + mask_local[0], effect_y + mask_local[1]);
            builder.scene.set_visible(root, true);
            self.diagnostics.extend(builder.diagnostics);
            Some(MaskDef {
                scene: builder.scene,
                invert: self.read_bool(object, "invert", false),
            })
        } else {
            None
        }
    }

    fn read_gfx_effect(
        &mut self,
        object: ObjectId,
        type_name: &str,
        depth: usize,
    ) -> (Effect, EffectParams) {
        let mut effect = Effect {
            blur_enabled: false,
            saturation: 1.0,
            ..Default::default()
        };
        let mut params = EffectParams::default();
        match type_name {
            "ColorOverlay" => {
                effect.colorization = 1.0;
                effect.colorization_color = self.read_color(object, "color", Color::WHITE);
            }
            "Colorize" => {
                let hue = self.read_number(object, "hue", 0.0);
                let sat = self.read_number(object, "saturation", 0.0);
                let light = self.read_number(object, "lightness", 0.0);
                let color =
                    if let Ok(QmlValue::String(text)) = self.engine.get_property(object, "color") {
                        if !text.is_empty() && text != "#ff000000" && text != "black" {
                            self.read_color(object, "color", Color::WHITE)
                        } else {
                            Color::parse(&hsl_to_css(hue, sat, light)).unwrap_or(Color::WHITE)
                        }
                    } else {
                        Color::parse(&hsl_to_css(hue, sat, light)).unwrap_or(Color::WHITE)
                    };
                effect.colorization = 1.0;
                effect.colorization_color = color;
            }
            "Desaturate" => {
                let amount = self
                    .read_number(object, "desaturation", 0.0)
                    .clamp(0.0, 1.0) as f32;
                effect.saturation = 1.0 - amount;
            }
            "Saturation" => {
                let mut amount = self.read_number(object, "saturation", 1.0) as f32;
                let alternative = self.read_number(object, "amount", 1.0) as f32;
                if (alternative - 1.0).abs() > 1e-4 {
                    amount = alternative;
                }
                effect.saturation = amount.max(0.0);
            }
            "BrightnessContrast" => {
                effect.brightness = self.read_number(object, "brightness", 0.0) as f32;
                effect.contrast = self.read_number(object, "contrast", 0.0) as f32;
            }
            "HueSaturation" => {
                let hue = self.read_number(object, "hue", 0.0);
                let sat = self.read_number(object, "saturation", 0.0);
                let light = self.read_number(object, "lightness", 0.0);
                effect.saturation = (1.0 + sat).max(0.0) as f32;
                if hue.abs() > 1e-4 || light.abs() > 1e-4 {
                    self.diagnostics.push(format!(
                        "HueSaturation {object}: hue/lightness are not supported by the offscreen effect renderer; saturation applied, hue={hue}, lightness={light}"
                    ));
                }
            }
            "GammaAdjust" => {
                params.gamma = self.read_number(object, "gamma", 1.0).max(1e-4) as f32;
            }
            "Levels" => {
                params.levels = [
                    self.read_number(object, "minimumInput", 0.0) as f32,
                    self.read_number(object, "maximumInput", 1.0) as f32,
                    self.read_number(object, "minimumOutput", 0.0) as f32,
                    self.read_number(object, "maximumOutput", 1.0) as f32,
                ];
            }
            "Threshold" => {
                params.op = 6;
                params.threshold = self.read_number(object, "threshold", 0.0) as f32;
                params.threshold_smoothness =
                    self.read_number(object, "smoothness", 0.0).max(0.0) as f32;
                if let Some(mask) = self.read_object_property(object, "maskSource") {
                    params.aux_scene =
                        self.build_world_aux_scene(object, mask, depth, "Threshold maskSource");
                }
            }
            "Blend" => {
                params.op = 1;
                let mode = self.read_number(object, "mode", 0.0).round() as i32;
                if !(0..=14).contains(&mode) {
                    self.diagnostics.push(format!(
                        "Blend {object}: blend mode {mode} is not supported by the effect renderer"
                    ));
                    params.op = 0;
                } else {
                    params.blend_mode = mode;
                }
                if let Some(fg) = self
                    .read_object_property(object, "foregroundSource")
                    .or_else(|| self.read_object_property(object, "source"))
                {
                    params.aux_scene =
                        self.build_world_aux_scene(object, fg, depth, "Blend foregroundSource");
                }
            }
            "DisplacementMap" => {
                params.op = 2;
                params.displacement = self.read_number(object, "displacement", 0.0) as f32;
                if let Some(disp) = self.read_object_property(object, "displacementSource") {
                    params.aux_scene = self.build_world_aux_scene(
                        object,
                        disp,
                        depth,
                        "DisplacementMap displacementSource",
                    );
                }
            }
            "Magnifier" => {
                params.op = 3;
                params.magnifier_zoom =
                    self.read_number(object, "zoomFactor", 1.0).max(0.01) as f32;
                params.magnifier_radius = self.read_number(object, "radius", 0.0).max(0.0) as f32;
            }
            "Perspective" => {
                params.op = 4;
                params.perspective_grid = self.read_bool(object, "grid", false);
                if let Some(matrix) = self.read_matrix3_property(object) {
                    params.perspective = matrix;
                } else if self.read_object_property(object, "homography").is_some()
                    || self.read_object_property(object, "matrix").is_some()
                {
                    self.diagnostics.push(format!(
                        "Perspective {object}: non-numeric homography/matrix is not supported; identity transform applied"
                    ));
                }
            }
            "DropShadow" => {
                let color = self.read_color(object, "color", Color::BLACK);
                let radius = self.read_number(object, "radius", 0.0).max(0.0) as f32;
                effect.shadow_enabled = true;
                effect.shadow_color = color;
                effect.shadow_opacity = 1.0;
                effect.shadow_blur = if radius > 0.0 { 1.0 } else { 0.0 };
                effect.blur_max = radius.max(0.0);
                effect.shadow_offset = [
                    self.read_number(object, "horizontalOffset", 0.0) as f32,
                    self.read_number(object, "verticalOffset", 0.0) as f32,
                ];
                let spread = self.read_number(object, "spread", 0.0);
                if spread.abs() > 1e-4 {
                    self.diagnostics.push(format!(
                        "DropShadow {object}: spread={spread} is approximated by the shadow opacity"
                    ));
                    effect.shadow_opacity = (1.0 + spread as f32).clamp(0.0, 1.0);
                }
            }
            "InnerShadow" => {
                let color = self.read_color(object, "color", Color::BLACK);
                let radius = self.read_number(object, "radius", 0.0).max(0.0) as f32;
                effect.shadow_enabled = true;
                effect.shadow_color = color;
                effect.shadow_opacity = 1.0;
                effect.shadow_blur = if radius > 0.0 { 1.0 } else { 0.0 };
                effect.blur_max = radius;
                effect.shadow_offset = [
                    self.read_number(object, "horizontalOffset", 0.0) as f32,
                    self.read_number(object, "verticalOffset", 0.0) as f32,
                ];
                params.op = 5;
                params.inner_shadow = true;
            }
            "Glow" => {
                let radius = self.read_number(object, "radius", 0.0).max(0.0) as f32;
                effect.shadow_enabled = true;
                effect.shadow_color = self.read_color(object, "color", Color::WHITE);
                effect.shadow_opacity = 1.0;
                effect.shadow_blur = if radius > 0.0 { 1.0 } else { 0.0 };
                effect.blur_max = radius;
                effect.shadow_offset = [0.0, 0.0];
            }
            "RectangularGlow" => {
                let radius = self.read_number(object, "glowRadius", 0.0).max(0.0) as f32;
                effect.shadow_enabled = true;
                effect.shadow_color = self.read_color(object, "color", Color::WHITE);
                let spread = self.read_number(object, "spread", 0.0) as f32;
                effect.shadow_opacity = if spread > 0.0 {
                    (spread / 2.0).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                effect.shadow_blur = if radius > 0.0 { 1.0 } else { 0.0 };
                effect.blur_max = radius;
                effect.shadow_offset = [0.0, 0.0];
            }
            "GaussianBlur" | "FastBlur" => {
                let mut radius = self.read_number(object, "radius", 0.0).max(0.0) as f32;
                if radius <= 0.0 && type_name == "GaussianBlur" {
                    radius = self.read_number(object, "deviation", 0.0).abs().max(0.0) as f32;
                }
                effect.blur_enabled = radius > 0.0;
                effect.blur = if radius > 0.0 { 1.0 } else { 0.0 };
                effect.blur_max = radius;
            }
            "DirectionalBlur" => {
                let mut radius = self.read_number(object, "radius", 0.0).max(0.0) as f32;
                if radius <= 0.0 {
                    radius = self.read_number(object, "length", 0.0).max(0.0) as f32;
                }
                let angle = self.read_number(object, "angle", 0.0);
                effect.blur_enabled = radius > 0.0;
                effect.blur = if radius > 0.0 { 1.0 } else { 0.0 };
                effect.blur_max = radius;
                params.blur_mode = BlurMode::Directional;
                params.direction_angle = (angle as f32).to_radians();
            }
            "MaskedBlur" => {
                let radius = self.read_number(object, "radius", 0.0).max(0.0) as f32;
                effect.blur_enabled = radius > 0.0;
                effect.blur = if radius > 0.0 { 1.0 } else { 0.0 };
                effect.blur_max = radius;
                params.blur_mode = BlurMode::Masked;
                params.op = 9;
                params.mask_blur_radius = radius;
                if let Some(mask) = self.read_object_property(object, "maskSource") {
                    params.aux_scene =
                        self.build_world_aux_scene(object, mask, depth, "MaskedBlur maskSource");
                }
            }
            "ZoomBlur" => {
                let length = self.read_number(object, "length", 0.0).max(0.0) as f32;
                let samples = self.read_number(object, "samples", 0.0).max(0.0) as f32;
                let max_radius = if length > 0.0 { length } else { samples * 0.25 };
                effect.blur_enabled = max_radius > 0.0;
                effect.blur = if max_radius > 0.0 { 1.0 } else { 0.0 };
                effect.blur_max = max_radius;
                params.blur_mode = BlurMode::Zoom;
                params.op = 7;
                params.zoom_length = max_radius;
                if let Some(off) = self.read_point_property(object, "offset") {
                    params.zoom_offset = off;
                }
            }
            "RadialBlur" => {
                let angle = self.read_number(object, "angle", 0.0).abs() as f32;
                effect.blur_enabled = angle > 0.0;
                effect.blur = if angle > 0.0 { 1.0 } else { 0.0 };
                effect.blur_max = angle;
                params.blur_mode = BlurMode::Radial;
                params.op = 8;
                params.radial_angle = angle;
            }
            "OpacityMask" => {}
            _ => {}
        }
        (effect, params)
    }

    fn read_matrix3_property(&self, object: ObjectId) -> Option<[f32; 9]> {
        for name in ["matrix", "homography"] {
            match self.engine.get_property(object, name).ok() {
                Some(QmlValue::Array(items)) if items.len() >= 9 => {
                    let mut m = [0.0f32; 9];
                    let mut ok = true;
                    for (i, slot) in m.iter_mut().enumerate() {
                        if let Some(v) = items[i].as_f64() {
                            *slot = v as f32;
                        } else {
                            ok = false;
                        }
                    }
                    if ok {
                        return Some(m);
                    }
                }
                Some(QmlValue::Map(map)) if map.len() >= 9 => {
                    let cols = [
                        "m11", "m12", "m13", "m21", "m22", "m23", "m31", "m32", "m33",
                    ];
                    let mut m = [0.0f32; 9];
                    let mut ok = true;
                    for (i, key) in cols.iter().enumerate() {
                        if let Some(QmlValue::Number(v)) = map.get(*key) {
                            m[i] = *v as f32;
                        } else {
                            ok = false;
                        }
                    }
                    if ok {
                        return Some(m);
                    }
                }
                _ => {}
            }
        }
        None
    }

    fn build_world_aux_scene(
        &mut self,
        owner: ObjectId,
        source: ObjectId,
        depth: usize,
        label: &str,
    ) -> Option<Scene> {
        if source == owner || self.effect_stack.contains(&source) {
            self.diagnostics.push(format!(
                "{label} {owner}: recursive or invalid auxiliary source ignored"
            ));
            return None;
        }
        let mut stack = self.effect_stack.clone();
        stack.push(source);
        let mut builder = SceneBuilder {
            engine: self.engine,
            base_dir: self.base_dir,
            video_frames: self.video_frames,
            scene: Scene::new(),
            diagnostics: Vec::new(),
            layer_groups: self.layer_groups.clone(),
            effect_stack: stack,
            exclude_windows: true,
            hidden_sources: self.hidden_sources.clone(),
            allow_hidden: true,
            pending_shader_textures: Vec::new(),
        };
        let scene = if let Some(root) = builder.push_object(None, source, depth + 1) {
            builder.scene.set_visible(root, true);
            builder.scene
        } else {
            Scene::new()
        };
        for diag in builder.diagnostics {
            if diag.contains("recursive") || diag.contains("cycle") {
                self.diagnostics.push(diag);
            }
        }
        Some(scene)
    }

    fn read_layer_effect(&mut self, object: ObjectId) -> Option<(Effect, EffectParams)> {
        let group = *self.layer_groups.get(&object)?;
        if let Ok(QmlValue::Bool(false)) = self.engine.get_property(group, "enabled") {
            return None;
        }
        let effect_object = match self.engine.get_property(group, "effect") {
            Ok(QmlValue::Object(id)) => id,
            _ => return None,
        };
        Some(self.read_effect(effect_object))
    }

    fn apply_common(&mut self, node: NodeId, object: ObjectId) {
        let x = self.read_number(object, "x", 0.0) as f32;
        let y = self.read_number(object, "y", 0.0) as f32;
        let mut width = self.read_number(object, "width", 0.0).max(0.0) as f32;
        if width <= 0.0 {
            width = self.read_number(object, "implicitWidth", 0.0).max(0.0) as f32;
        }
        let mut height = self.read_number(object, "height", 0.0).max(0.0) as f32;
        if height <= 0.0 {
            height = self.read_number(object, "implicitHeight", 0.0).max(0.0) as f32;
        }
        let z = self.read_number(object, "z", 0.0).round() as i32;
        let opacity = self.read_number(object, "opacity", 1.0).clamp(0.0, 1.0) as f32;
        let visible = self.read_bool(object, "visible", true);
        let rotation = self.read_number(object, "rotation", 0.0) as f32;
        let scale = self.read_number(object, "scale", 1.0) as f32;
        let clip = self.read_bool(object, "clip", false);
        let clip_radius = self.read_number(object, "radius", 0.0).max(0.0) as f32;

        self.scene.set_size(node, width, height);
        self.scene.set_translation(node, x, y);
        if rotation != 0.0 {
            self.scene.set_rotation(node, rotation.to_radians());
        }
        if scale != 1.0 {
            self.scene.set_scale(node, scale, scale);
        }
        self.scene.set_opacity(node, opacity);
        self.scene.set_visible(node, visible);
        self.scene.set_z(node, z);
        if clip {
            self.scene
                .set_rounded_clip(node, Some(ClipRect::full(width, height)), clip_radius);
        }
    }

    fn read_border(&mut self, object: ObjectId) -> Option<Border> {
        if let Some(group) = self.read_object_property(object, "border") {
            let width = self.read_number(group, "width", 0.0).max(0.0) as f32;
            if width <= 0.0 {
                return None;
            }
            let color = self.read_color(group, "color", Color::BLACK);
            return Some(Border::new(width, color));
        }
        if let Ok(QmlValue::Map(map)) = self.engine.get_property(object, "border") {
            let width = match map.get("width") {
                Some(QmlValue::Number(n)) => *n,
                _ => 0.0,
            }
            .max(0.0) as f32;
            if width <= 0.0 {
                return None;
            }
            let color = match map.get("color") {
                Some(QmlValue::String(s)) => Color::parse(s).unwrap_or(Color::BLACK),
                _ => Color::BLACK,
            };
            return Some(Border::new(width, color));
        }
        None
    }

    fn read_text_style(&mut self, object: ObjectId) -> TextStyle {
        let mut style = TextStyle::default();
        let horizontal = self.read_number(object, "horizontalAlignment", 0.0).round() as i64;
        style.horizontal_alignment = if horizontal & 4 != 0 {
            HorizontalAlignment::Center
        } else if horizontal & 2 != 0 {
            HorizontalAlignment::Right
        } else {
            HorizontalAlignment::Left
        };
        let vertical = self.read_number(object, "verticalAlignment", 32.0).round() as i64;
        style.vertical_alignment = if vertical & 128 != 0 {
            VerticalAlignment::Center
        } else if vertical & 64 != 0 {
            VerticalAlignment::Bottom
        } else {
            VerticalAlignment::Top
        };
        style.wrap_mode = match self.read_number(object, "wrapMode", 0.0).round() as i64 {
            1 => TextWrapMode::WordWrap,
            2 => TextWrapMode::WrapAnywhere,
            3 => TextWrapMode::Wrap,
            _ => TextWrapMode::NoWrap,
        };
        style.elide = match self.read_number(object, "elide", 0.0).round() as i64 {
            1 => TextElideMode::ElideRight,
            2 => TextElideMode::ElideLeft,
            3 => TextElideMode::ElideMiddle,
            _ => TextElideMode::None,
        };
        let max_lines = self.read_number(object, "maximumLineCount", 0.0).round() as i64;
        style.max_lines = if max_lines > 0 {
            Some(max_lines as usize)
        } else {
            None
        };
        // Text.RichText (3) and Text.AutoText (2) accept basic rich markup.
        let text_format = self.read_number(object, "textFormat", 0.0).round() as i64;
        style.rich_text = matches!(text_format, 2 | 3);
        if let Some(font) = self.read_object_property(object, "font") {
            let family = self.read_string(font, "family", "");
            if !family.is_empty() {
                style.font_family = family;
            }
            let pixel_size = self.read_number(font, "pixelSize", 0.0);
            if pixel_size > 0.0 {
                style.font_size = pixel_size as f32;
            } else {
                let point_size = self.read_number(font, "pointSize", 0.0);
                if point_size > 0.0 {
                    style.font_size = (point_size * 4.0 / 3.0) as f32;
                }
            }
            if self.read_bool(font, "bold", false) {
                style.weight = 700;
            } else {
                let weight = self.read_number(font, "weight", 400.0) as i64;
                if (100..=900).contains(&weight) {
                    style.weight = weight as u16;
                }
            }
            style.italic = self.read_bool(font, "italic", false);
            let spacing = self.read_number(font, "letterSpacing", 0.0);
            if spacing != 0.0 {
                style.letter_spacing = spacing as f32;
            }
        } else if let Ok(QmlValue::Map(map)) = self.engine.get_property(object, "font") {
            if let Some(QmlValue::String(family)) = map.get("family") {
                if !family.is_empty() {
                    style.font_family = family.clone();
                }
            }
            let pixel_size = match map.get("pixelSize") {
                Some(QmlValue::Number(n)) => *n,
                _ => 0.0,
            };
            if pixel_size > 0.0 {
                style.font_size = pixel_size as f32;
            } else {
                let point_size = match map.get("pointSize") {
                    Some(QmlValue::Number(n)) => *n,
                    _ => 0.0,
                };
                if point_size > 0.0 {
                    style.font_size = (point_size * 4.0 / 3.0) as f32;
                }
            }
            let bold = matches!(map.get("bold"), Some(QmlValue::Bool(true)));
            if bold {
                style.weight = 700;
            } else if let Some(QmlValue::Number(weight)) = map.get("weight") {
                if (100.0..=900.0).contains(weight) {
                    style.weight = *weight as u16;
                }
            }
            style.italic = matches!(map.get("italic"), Some(QmlValue::Bool(true)));
            if let Some(QmlValue::Number(spacing)) = map.get("letterSpacing") {
                if *spacing != 0.0 {
                    style.letter_spacing = *spacing as f32;
                }
            }
        }
        style
    }

    fn read_color(&mut self, object: ObjectId, name: &str, fallback: Color) -> Color {
        let value = self.read_string(object, name, "");
        if value.is_empty() {
            return fallback;
        }
        match Color::parse(&value) {
            Ok(color) => color,
            Err(err) => {
                self.diagnostics
                    .push(format!("invalid color on object {object} '{name}': {err}"));
                fallback
            }
        }
    }

    fn read_object_property(&self, object: ObjectId, name: &str) -> Option<ObjectId> {
        match self.engine.get_property(object, name) {
            Ok(QmlValue::Object(id)) => Some(id),
            _ => None,
        }
    }

    fn read_number(&self, object: ObjectId, name: &str, default: f64) -> f64 {
        match self.engine.get_property(object, name) {
            Ok(QmlValue::Number(n)) => n,
            Ok(QmlValue::Bool(b)) => {
                if b {
                    1.0
                } else {
                    0.0
                }
            }
            _ => default,
        }
    }

    fn read_bool(&self, object: ObjectId, name: &str, default: bool) -> bool {
        match self.engine.get_property(object, name) {
            Ok(QmlValue::Bool(b)) => b,
            Ok(QmlValue::Number(n)) => n != 0.0,
            Ok(QmlValue::Null) | Ok(QmlValue::Undefined) => default,
            _ => default,
        }
    }

    fn read_string(&self, object: ObjectId, name: &str, default: &str) -> String {
        match self.engine.get_property(object, name) {
            Ok(QmlValue::String(s)) => s,
            Ok(QmlValue::Number(n)) => {
                if n.fract() == 0.0 {
                    format!("{}", n as i64)
                } else {
                    n.to_string()
                }
            }
            Ok(QmlValue::Bool(b)) => b.to_string(),
            _ => default.to_string(),
        }
    }
}

impl Default for QmlDocument {
    fn default() -> Self {
        Self::new()
    }
}

fn is_gfx_effect_type(type_name: &str) -> bool {
    matches!(
        type_name,
        "ColorOverlay"
            | "Colorize"
            | "Desaturate"
            | "Saturation"
            | "BrightnessContrast"
            | "HueSaturation"
            | "GammaAdjust"
            | "Levels"
            | "Threshold"
            | "Blend"
            | "OpacityMask"
            | "DisplacementMap"
            | "DropShadow"
            | "InnerShadow"
            | "Glow"
            | "RectangularGlow"
            | "GaussianBlur"
            | "FastBlur"
            | "DirectionalBlur"
            | "ZoomBlur"
            | "MaskedBlur"
            | "RadialBlur"
            | "LinearGradient"
            | "RadialGradient"
            | "ConicalGradient"
            | "Magnifier"
            | "Perspective"
    )
}

fn hsl_to_css(hue: f64, saturation: f64, lightness: f64) -> String {
    let h = (hue.rem_euclid(1.0)) * 6.0;
    let s = saturation.clamp(0.0, 1.0);
    let l = lightness.clamp(0.0, 1.0);
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h % 2.0) - 1.0).abs());
    let (r1, g1, b1) = match h.floor() as i32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = l - c * 0.5;
    let r = ((r1 + m) * 255.0).round().clamp(0.0, 255.0) as u32;
    let g = ((g1 + m) * 255.0).round().clamp(0.0, 255.0) as u32;
    let b = ((b1 + m) * 255.0).round().clamp(0.0, 255.0) as u32;
    format!("#{r:02x}{g:02x}{b:02x}")
}

fn is_non_visual_type(type_name: &str) -> bool {
    matches!(
        type_name,
        "Gradient"
            | "GradientStop"
            | "LinearGradient"
            | "RadialGradient"
            | "ShapePath"
            | "PathLine"
            | "PathArc"
            | "PathAngleArc"
            | "PathMove"
            | "PathPolyline"
            | "PathSvg"
            | "PathCubic"
            | "PathQuad"
            | "layer"
            | "MediaPlayer"
            | "AudioOutput"
            | "AudioInput"
            | "SoundEffect"
            | "MediaMetaData"
            | "border"
            | "clippingRectangleBorder"
            | "Action"
            | "Settings"
            | "Config"
            | "Plasmoid"
            | "ConfigModel"
            | "ConfigPropertyMap"
            | "CanvasContext2D"
            | "CanvasGradient"
            | "CanvasPattern"
    )
}

#[inline]
fn cv_map_str(map: &std::collections::BTreeMap<String, QmlValue>, key: &str) -> String {
    match map.get(key) {
        Some(QmlValue::String(s)) => s.clone(),
        Some(QmlValue::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

#[inline]
fn cv_map_num(map: &std::collections::BTreeMap<String, QmlValue>, key: &str, default: f64) -> f64 {
    match map.get(key) {
        Some(QmlValue::Number(n)) if n.is_finite() => *n,
        Some(QmlValue::Bool(b)) => {
            if *b {
                1.0
            } else {
                0.0
            }
        }
        _ => default,
    }
}

#[inline]
fn cv_map_bool(
    map: &std::collections::BTreeMap<String, QmlValue>,
    key: &str,
    default: bool,
) -> bool {
    match map.get(key) {
        Some(QmlValue::Bool(b)) => *b,
        Some(QmlValue::Number(n)) => *n != 0.0,
        _ => default,
    }
}

fn cv_map_array(map: &std::collections::BTreeMap<String, QmlValue>, key: &str) -> Vec<QmlValue> {
    match map.get(key) {
        Some(QmlValue::Array(items)) => items.clone(),
        _ => Vec::new(),
    }
}

fn cv_cmd_transform(cmd: &std::collections::BTreeMap<String, QmlValue>) -> [f32; 6] {
    match cmd.get("transform") {
        Some(QmlValue::Array(items)) if items.len() == 6 => [
            items[0].as_f64().unwrap_or(1.0) as f32,
            items[1].as_f64().unwrap_or(0.0) as f32,
            items[2].as_f64().unwrap_or(0.0) as f32,
            items[3].as_f64().unwrap_or(1.0) as f32,
            items[4].as_f64().unwrap_or(0.0) as f32,
            items[5].as_f64().unwrap_or(0.0) as f32,
        ],
        _ => [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
    }
}

fn cv_is_identity(m: [f32; 6]) -> bool {
    (m[0] - 1.0).abs() < 1e-5
        && m[1].abs() < 1e-5
        && m[2].abs() < 1e-5
        && (m[3] - 1.0).abs() < 1e-5
        && m[4].abs() < 1e-5
        && m[5].abs() < 1e-5
}

fn cv_transform_point(m: [f32; 6], x: f32, y: f32) -> [f32; 2] {
    [m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]]
}

fn cv_transform_rect_bounds(m: [f32; 6], x: f32, y: f32, w: f32, h: f32) -> RectF {
    let corners = [
        cv_transform_point(m, x, y),
        cv_transform_point(m, x + w, y),
        cv_transform_point(m, x, y + h),
        cv_transform_point(m, x + w, y + h),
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
        width: max_x - min_x,
        height: max_y - min_y,
    }
}

fn cv_matrix_scale(m: [f32; 6]) -> f32 {
    let sx = (m[0] * m[0] + m[1] * m[1]).sqrt();
    let sy = (m[2] * m[2] + m[3] * m[3]).sqrt();
    ((sx + sy) * 0.5).max(0.0001)
}

fn cv_apply_matrix_transform(scene: &mut Scene, node: NodeId, m: [f32; 6]) {
    if cv_is_identity(m) {
        return;
    }
    let sx = (m[0] * m[0] + m[1] * m[1]).sqrt();
    let sy = (m[2] * m[2] + m[3] * m[3]).sqrt();
    let rotation = m[1].atan2(m[0]);
    if rotation.abs() > 1e-5 {
        scene.set_rotation(node, rotation);
    }
    let base = scene
        .node(node)
        .map(|n| n.transform.scale)
        .unwrap_or([1.0, 1.0]);
    if (sx - 1.0).abs() > 1e-5 || (sy - 1.0).abs() > 1e-5 {
        scene.set_scale(node, base[0] * sx, base[1] * sy);
    }
}

struct CanvasPaint {
    color: Color,
    gradient: Option<Gradient>,
}

fn cv_style_paint(
    style: &std::collections::BTreeMap<String, QmlValue>,
    key: &str,
    engine: &Engine,
) -> CanvasPaint {
    match style.get(key) {
        Some(QmlValue::String(text)) => CanvasPaint {
            color: Color::parse(text).unwrap_or(Color::BLACK),
            gradient: None,
        },
        Some(QmlValue::Object(id)) => {
            if let Ok(QmlValue::Map(g)) = engine.get_property(*id, "__gradient") {
                if let Some(gradient) = cv_gradient_from_map(&g) {
                    let color = cv_gradient_first_color(&gradient);
                    return CanvasPaint {
                        color,
                        gradient: Some(gradient),
                    };
                }
            }
            CanvasPaint {
                color: Color::BLACK,
                gradient: None,
            }
        }
        _ => CanvasPaint {
            color: Color::BLACK,
            gradient: None,
        },
    }
}

fn cv_gradient_from_map(g: &std::collections::BTreeMap<String, QmlValue>) -> Option<Gradient> {
    let stops_value = g.get("stops")?;
    let QmlValue::Array(entries) = stops_value else {
        return None;
    };
    let mut stops: Vec<GradientStop> = Vec::new();
    for entry in entries {
        let QmlValue::Map(m) = entry else {
            continue;
        };
        let offset = cv_map_num(m, "offset", 0.0) as f32;
        let color = Color::parse(&cv_map_str(m, "color")).unwrap_or(Color::BLACK);
        stops.push(GradientStop::new(offset.clamp(0.0, 1.0), color));
    }
    if stops.is_empty() {
        return None;
    }
    stops.sort_by(|a, b| a.offset.total_cmp(&b.offset));
    let coords: Vec<f32> = g
        .get("coords")
        .and_then(|v| match v {
            QmlValue::Array(items) => Some(
                items
                    .iter()
                    .filter_map(|v| v.as_f64().map(|n| n as f32))
                    .collect(),
            ),
            _ => None,
        })
        .unwrap_or_default();
    match cv_map_str(g, "kind").as_str() {
        "linear" if coords.len() >= 4 => Some(Gradient::Linear {
            start: [coords[0], coords[1]],
            end: [coords[2], coords[3]],
            stops,
        }),
        "radial" if coords.len() >= 6 => Some(Gradient::radial(
            [coords[3], coords[4]],
            coords[5].max(coords[2]).max(1.0),
            stops,
        )),
        _ => None,
    }
}

fn cv_style_pattern_source(
    style: &std::collections::BTreeMap<String, QmlValue>,
    key: &str,
    engine: &Engine,
) -> Option<String> {
    let Some(QmlValue::Object(id)) = style.get(key) else {
        return None;
    };
    let Ok(QmlValue::Map(pattern)) = engine.get_property(*id, "__pattern") else {
        return None;
    };
    match pattern.get("image") {
        Some(QmlValue::String(s)) if !s.trim().is_empty() => Some(s.clone()),
        _ => None,
    }
}

fn cv_gradient_first_color(g: &Gradient) -> Color {
    match g {
        Gradient::Linear { stops, .. } | Gradient::Radial { stops, .. } => {
            stops.first().map(|s| s.color).unwrap_or(Color::BLACK)
        }
    }
}

fn cv_apply_fill(
    shape: &mut ShapePath,
    style: &std::collections::BTreeMap<String, QmlValue>,
    key: &str,
    engine: &Engine,
) {
    let paint = cv_style_paint(style, key, engine);
    shape.fill = Some(paint.color);
    shape.fill_gradient = paint.gradient;
}

fn cv_apply_stroke(
    shape: &mut ShapePath,
    style: &std::collections::BTreeMap<String, QmlValue>,
    key: &str,
    engine: &Engine,
    m: [f32; 6],
) {
    let paint = cv_style_paint(style, key, engine);
    let color = paint
        .gradient
        .as_ref()
        .map(cv_gradient_first_color)
        .unwrap_or(paint.color);
    let width = (cv_map_num(style, "lineWidth", 1.0).max(0.0) as f32) * cv_matrix_scale(m);
    let mut stroke = Stroke::new(width, color);
    stroke.cap = match cv_map_str(style, "lineCap").as_str() {
        "round" => LineCap::Round,
        "square" => LineCap::Square,
        _ => LineCap::Flat,
    };
    stroke.join = match cv_map_str(style, "lineJoin").as_str() {
        "round" => LineJoin::Round,
        "bevel" => LineJoin::Bevel,
        _ => LineJoin::Miter,
    };
    stroke.miter_limit = cv_map_num(style, "miterLimit", 10.0).max(1.0) as f32;
    let dash: Vec<f32> = match style.get("lineDash") {
        Some(QmlValue::Array(items)) => items
            .iter()
            .filter_map(|v| v.as_f64().map(|n| n as f32))
            .collect(),
        _ => Vec::new(),
    };
    if dash.len() >= 2 && dash.iter().all(|v| *v >= 0.0) && dash.iter().sum::<f32>() > 0.0 {
        stroke = stroke.dash(&dash, cv_map_num(style, "lineDashOffset", 0.0) as f32);
    }
    shape.stroke = Some(stroke);
}

fn cv_arc_sweep(start: f32, end: f32, anticlockwise: bool) -> f32 {
    let tau = std::f32::consts::TAU;
    let raw = end - start;
    if anticlockwise {
        if raw <= -tau {
            -tau
        } else {
            let mut d = (-raw).rem_euclid(tau);
            if d == 0.0 && raw != 0.0 {
                d = 0.0;
            }
            -d
        }
    } else if raw >= tau {
        tau
    } else {
        raw.rem_euclid(tau)
    }
}

fn cv_build_shape_path(ops: &[QmlValue], m: [f32; 6]) -> ShapePath {
    let mut path = ShapePath::new([0.0, 0.0]);
    let mut current = [0.0f32, 0.0];
    let mut subpath_start = [0.0f32, 0.0];
    let canvas_transform = |x: f32, y: f32| cv_transform_point(m, x, y);
    for op in ops {
        let QmlValue::Map(map) = op else {
            continue;
        };
        match cv_map_str(map, "op").as_str() {
            "moveTo" => {
                let p = [
                    cv_map_num(map, "x", 0.0) as f32,
                    cv_map_num(map, "y", 0.0) as f32,
                ];
                current = p;
                subpath_start = p;
                path.commands
                    .push(PathCommand::MoveTo(canvas_transform(p[0], p[1])));
            }
            "lineTo" => {
                let p = [
                    cv_map_num(map, "x", 0.0) as f32,
                    cv_map_num(map, "y", 0.0) as f32,
                ];
                path.commands
                    .push(PathCommand::LineTo(canvas_transform(p[0], p[1])));
                current = p;
            }
            "quadraticCurveTo" => {
                let cp = [
                    cv_map_num(map, "cpx", 0.0) as f32,
                    cv_map_num(map, "cpy", 0.0) as f32,
                ];
                let to = [
                    cv_map_num(map, "x", 0.0) as f32,
                    cv_map_num(map, "y", 0.0) as f32,
                ];
                let c1 = [
                    current[0] + 2.0 / 3.0 * (cp[0] - current[0]),
                    current[1] + 2.0 / 3.0 * (cp[1] - current[1]),
                ];
                let c2 = [
                    to[0] + 2.0 / 3.0 * (cp[0] - to[0]),
                    to[1] + 2.0 / 3.0 * (cp[1] - to[1]),
                ];
                path.commands.push(PathCommand::CubicTo(
                    canvas_transform(c1[0], c1[1]),
                    canvas_transform(c2[0], c2[1]),
                    canvas_transform(to[0], to[1]),
                ));
                current = to;
            }
            "bezierCurveTo" => {
                let c1 = [
                    cv_map_num(map, "cp1x", 0.0) as f32,
                    cv_map_num(map, "cp1y", 0.0) as f32,
                ];
                let c2 = [
                    cv_map_num(map, "cp2x", 0.0) as f32,
                    cv_map_num(map, "cp2y", 0.0) as f32,
                ];
                let to = [
                    cv_map_num(map, "x", 0.0) as f32,
                    cv_map_num(map, "y", 0.0) as f32,
                ];
                path.commands.push(PathCommand::CubicTo(
                    canvas_transform(c1[0], c1[1]),
                    canvas_transform(c2[0], c2[1]),
                    canvas_transform(to[0], to[1]),
                ));
                current = to;
            }
            "arc" | "ellipse" => {
                let cx = cv_map_num(map, "x", 0.0) as f32;
                let cy = cv_map_num(map, "y", 0.0) as f32;
                let (rx, ry) = if cv_map_str(map, "op") == "arc" {
                    let r = cv_map_num(map, "radius", 0.0) as f32;
                    (r, r)
                } else {
                    (
                        cv_map_num(map, "rx", 0.0) as f32,
                        cv_map_num(map, "ry", 0.0) as f32,
                    )
                };
                let start = cv_map_num(map, "start", 0.0) as f32;
                let end = cv_map_num(map, "end", 0.0) as f32;
                let anticlockwise = cv_map_bool(map, "anticlockwise", false);
                let sweep = cv_arc_sweep(start, end, anticlockwise);
                let start_pt = [cx + rx * start.cos(), cy + ry * start.sin()];
                if path.commands.is_empty() {
                    let p = canvas_transform(start_pt[0], start_pt[1]);
                    path.commands.push(PathCommand::MoveTo(p));
                }
                let scale = cv_matrix_scale(m);
                let center = canvas_transform(cx, cy);
                path.commands.push(PathCommand::AngleArc {
                    center,
                    rx: (rx * scale).abs(),
                    ry: (ry * scale).abs(),
                    start_deg: start.to_degrees(),
                    sweep_deg: sweep.to_degrees(),
                });
                let end_pt = [cx + rx * end.cos(), cy + ry * end.sin()];
                current = end_pt;
            }
            "arcTo" => {
                let p = [
                    cv_map_num(map, "x1", 0.0) as f32,
                    cv_map_num(map, "y1", 0.0) as f32,
                ];
                path.commands
                    .push(PathCommand::LineTo(canvas_transform(p[0], p[1])));
                current = p;
            }
            "rect" => {
                let x = cv_map_num(map, "x", 0.0) as f32;
                let y = cv_map_num(map, "y", 0.0) as f32;
                let w = cv_map_num(map, "w", 0.0) as f32;
                let h = cv_map_num(map, "h", 0.0) as f32;
                let (x0, y0, x1, y1) = (x.min(x + w), y.min(y + h), x.max(x + w), y.max(y + h));
                let pts = [(x0, y0), (x1, y0), (x1, y1), (x0, y1)];
                for (i, p) in pts.iter().enumerate() {
                    let tp = canvas_transform(p.0, p.1);
                    if i == 0 {
                        path.commands.push(PathCommand::MoveTo(tp));
                    } else {
                        path.commands.push(PathCommand::LineTo(tp));
                    }
                }
                path.commands.push(PathCommand::Close);
                current = [x0, y0];
                subpath_start = current;
            }
            "roundRect" => {
                let x = cv_map_num(map, "x", 0.0) as f32;
                let y = cv_map_num(map, "y", 0.0) as f32;
                let w = cv_map_num(map, "w", 0.0) as f32;
                let h = cv_map_num(map, "h", 0.0) as f32;
                let radii: Vec<f32> = cv_map_array(map, "radii")
                    .iter()
                    .filter_map(|v| v.as_f64().map(|n| n as f32))
                    .collect();
                let r0 = *radii.first().unwrap_or(&0.0);
                let (tl, tr, br, bl) = match radii.len() {
                    0 | 1 => (r0, r0, r0, r0),
                    2 => (r0, radii[1], r0, radii[1]),
                    3 => (r0, radii[1], radii[2], radii[1]),
                    _ => (r0, radii[1], radii[2], radii[3]),
                };
                let max_r = w.abs().min(h.abs()) * 0.5;
                let (tl, tr, br, bl) = (tl.min(max_r), tr.min(max_r), br.min(max_r), bl.min(max_r));
                let (x0, y0, x1, y1) = (x.min(x + w), y.min(y + h), x.max(x + w), y.max(y + h));
                let scale = cv_matrix_scale(m);
                let pt = |px: f32, py: f32| canvas_transform(px, py);
                path.commands.push(PathCommand::MoveTo(pt(x0 + tl, y0)));
                path.commands.push(PathCommand::LineTo(pt(x1 - tr, y0)));
                if tr > 0.0 {
                    path.commands.push(PathCommand::AngleArc {
                        center: pt(x1 - tr, y0 + tr),
                        rx: tr * scale,
                        ry: tr * scale,
                        start_deg: -90.0,
                        sweep_deg: 90.0,
                    });
                }
                path.commands.push(PathCommand::LineTo(pt(x1, y1 - br)));
                if br > 0.0 {
                    path.commands.push(PathCommand::AngleArc {
                        center: pt(x1 - br, y1 - br),
                        rx: br * scale,
                        ry: br * scale,
                        start_deg: 0.0,
                        sweep_deg: 90.0,
                    });
                }
                path.commands.push(PathCommand::LineTo(pt(x0 + bl, y1)));
                if bl > 0.0 {
                    path.commands.push(PathCommand::AngleArc {
                        center: pt(x0 + bl, y1 - bl),
                        rx: bl * scale,
                        ry: bl * scale,
                        start_deg: 90.0,
                        sweep_deg: 90.0,
                    });
                }
                path.commands.push(PathCommand::LineTo(pt(x0, y0 + tl)));
                if tl > 0.0 {
                    path.commands.push(PathCommand::AngleArc {
                        center: pt(x0 + tl, y0 + tl),
                        rx: tl * scale,
                        ry: tl * scale,
                        start_deg: 180.0,
                        sweep_deg: 90.0,
                    });
                }
                path.commands.push(PathCommand::Close);
                current = [x0 + tl, y0];
                subpath_start = current;
            }
            "closePath" => {
                path.commands.push(PathCommand::Close);
                current = subpath_start;
            }
            _ => {}
        }
    }
    path
}

fn cv_path_bounds(ops: &[QmlValue], m: [f32; 6]) -> Option<RectF> {
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    let mut include = |p: [f32; 2]| {
        min_x = min_x.min(p[0]);
        min_y = min_y.min(p[1]);
        max_x = max_x.max(p[0]);
        max_y = max_y.max(p[1]);
    };
    let transform = |x: f32, y: f32| cv_transform_point(m, x, y);
    for op in ops {
        let QmlValue::Map(map) = op else {
            continue;
        };
        match cv_map_str(map, "op").as_str() {
            "moveTo" | "lineTo" | "arcTo" => {
                for (xk, yk) in [("x", "y"), ("x1", "y1"), ("x2", "y2")] {
                    if map.contains_key(xk) {
                        include(transform(
                            cv_map_num(map, xk, 0.0) as f32,
                            cv_map_num(map, yk, 0.0) as f32,
                        ));
                    }
                }
            }
            "quadraticCurveTo" => {
                for (xk, yk) in [("cpx", "cpy"), ("x", "y")] {
                    include(transform(
                        cv_map_num(map, xk, 0.0) as f32,
                        cv_map_num(map, yk, 0.0) as f32,
                    ));
                }
            }
            "bezierCurveTo" => {
                for (xk, yk) in [("cp1x", "cp1y"), ("cp2x", "cp2y"), ("x", "y")] {
                    include(transform(
                        cv_map_num(map, xk, 0.0) as f32,
                        cv_map_num(map, yk, 0.0) as f32,
                    ));
                }
            }
            "arc" | "ellipse" => {
                let cx = cv_map_num(map, "x", 0.0) as f32;
                let cy = cv_map_num(map, "y", 0.0) as f32;
                let (rx, ry) = if cv_map_str(map, "op") == "arc" {
                    let r = cv_map_num(map, "radius", 0.0) as f32;
                    (r, r)
                } else {
                    (
                        cv_map_num(map, "rx", 0.0) as f32,
                        cv_map_num(map, "ry", 0.0) as f32,
                    )
                };
                for (dx, dy) in [(-rx, -ry), (rx, -ry), (rx, ry), (-rx, ry)] {
                    include(transform(cx + dx, cy + dy));
                }
            }
            "rect" | "roundRect" => {
                let x = cv_map_num(map, "x", 0.0) as f32;
                let y = cv_map_num(map, "y", 0.0) as f32;
                let w = cv_map_num(map, "w", 0.0) as f32;
                let h = cv_map_num(map, "h", 0.0) as f32;
                for (px, py) in [(x, y), (x + w, y), (x + w, y + h), (x, y + h)] {
                    include(transform(px, py));
                }
            }
            _ => {}
        }
    }
    if !min_x.is_finite() || !min_y.is_finite() {
        return None;
    }
    Some(RectF {
        x: min_x,
        y: min_y,
        width: (max_x - min_x).max(0.0),
        height: (max_y - min_y).max(0.0),
    })
}

fn cv_command_bounds(
    cmd: &std::collections::BTreeMap<String, QmlValue>,
    _canvas_w: f32,
    _canvas_h: f32,
) -> Option<RectF> {
    let kind = cv_map_str(cmd, "kind");
    let m = cv_cmd_transform(cmd);
    match kind.as_str() {
        "fillRect" | "strokeRect" => Some(cv_transform_rect_bounds(
            m,
            cv_map_num(cmd, "x", 0.0) as f32,
            cv_map_num(cmd, "y", 0.0) as f32,
            cv_map_num(cmd, "w", 0.0) as f32,
            cv_map_num(cmd, "h", 0.0) as f32,
        )),
        "fill" | "stroke" => cv_path_bounds(&cv_map_array(cmd, "path"), m),
        "drawImage" => Some(cv_transform_rect_bounds(
            m,
            cv_map_num(cmd, "x", 0.0) as f32,
            cv_map_num(cmd, "y", 0.0) as f32,
            cv_map_num(cmd, "w", 0.0) as f32,
            cv_map_num(cmd, "h", 0.0) as f32,
        )),
        _ => None,
    }
}

fn cv_parse_canvas_font(font: &str) -> (f32, u16, bool, String) {
    let mut size = 10.0f32;
    let mut weight = 400u16;
    let mut italic = false;
    let mut family = String::new();
    let mut saw_size = false;
    for token in font.split_whitespace() {
        let lower = token.to_ascii_lowercase();
        if lower == "bold" {
            weight = 700;
        } else if lower == "italic" || lower == "oblique" {
            italic = true;
        } else if !saw_size {
            if let Some(v) = lower.strip_suffix("px") {
                if let Ok(n) = v.parse::<f32>() {
                    size = n;
                    saw_size = true;
                }
            } else if let Some(v) = lower.strip_suffix("pt") {
                if let Ok(n) = v.parse::<f32>() {
                    size = n * 4.0 / 3.0;
                    saw_size = true;
                }
            }
        } else if family.is_empty() {
            family = token.trim_matches(|c| c == '"' || c == '\'').to_string();
        }
    }
    (size.max(1.0), weight, italic, family)
}

fn number_from_value(value: &QmlValue) -> Option<f64> {
    match value {
        QmlValue::Number(n) => Some(*n),
        QmlValue::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        _ => None,
    }
}

fn flatten_numeric_value(value: &QmlValue, out: &mut Vec<f32>) {
    match value {
        QmlValue::Number(n) => out.push(*n as f32),
        QmlValue::Bool(b) => out.push(if *b { 1.0 } else { 0.0 }),
        QmlValue::Array(items) => {
            for item in items {
                flatten_numeric_value(item, out);
            }
        }
        QmlValue::Map(map) => {
            for item in map.values() {
                flatten_numeric_value(item, out);
            }
        }
        _ => {}
    }
}

fn css_color(hex: &str) -> Color {
    Color::parse(hex).unwrap_or(Color::BLACK)
}

fn mix_color(a: Color, b: Color, t: f32) -> Color {
    let t = t.clamp(0.0, 1.0);
    Color {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: a.a + (b.a - a.a) * t,
    }
}

fn fade(color: Color, alpha: f32) -> Color {
    Color {
        a: (color.a * alpha).clamp(0.0, 1.0),
        ..color
    }
}

fn is_control_visual_type(type_name: &str) -> bool {
    matches!(
        type_name,
        "Control"
            | "Pane"
            | "Frame"
            | "Page"
            | "ScrollablePage"
            | "ToolBar"
            | "Header"
            | "Footer"
            | "ApplicationHeader"
            | "HeaderView"
            | "GroupBox"
            | "Container"
            | "FormLayout"
            | "ScrollView"
            | "DialogButtonBox"
            | "Button"
            | "ToolButton"
            | "RoundButton"
            | "DelayButton"
            | "AbstractButton"
            | "DialogButton"
            | "CheckBox"
            | "RadioButton"
            | "Switch"
            | "CheckDelegate"
            | "RadioDelegate"
            | "SwitchDelegate"
            | "SwipeDelegate"
            | "ItemDelegate"
            | "BasicListItem"
            | "SwipeListItem"
            | "Slider"
            | "RangeSlider"
            | "ProgressBar"
            | "BusyIndicator"
            | "ScrollBar"
            | "TextField"
            | "TextArea"
            | "ComboBox"
            | "TabBar"
            | "TabButton"
            | "Popup"
            | "Dialog"
            | "Menu"
            | "MenuItem"
            | "MenuSeparator"
            | "Drawer"
            | "ToolTip"
            | "PageIndicator"
    )
}

fn resolve_image_path(source: &str, base_dir: Option<&Path>) -> PathBuf {
    let source = source.trim();
    let source = source.strip_prefix("file://").unwrap_or(source);
    let path = PathBuf::from(source);
    if path.is_absolute() {
        return path;
    }
    match base_dir {
        Some(dir) => dir.join(path),
        None => path,
    }
}
