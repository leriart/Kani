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
    looks_like_glsl, translate_glsl_fragment, validate_user_shader, Border, ClipRect, Color,
    Effect, GlslUniform, GlslUniformKind, Gradient, GradientStop, HorizontalAlignment, ImageData,
    ImageFit, ImageSource, LineCap, LineJoin, MaskDef, NodeId, NodeKind, PathCommand, RectF, Scene,
    ShapePath, Stroke, TextElideMode, TextStyle, TextWrapMode, VerticalAlignment,
};
use qml_runtime::{BuiltinKind, Engine, LoadError, ObjectId, QmlValue};
use qml_syntax::PropertyKind;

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
        if self
            .engine
            .type_name(object)
            .is_some_and(is_window_type)
        {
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
    pub fn scene_for_window_sized(
        &mut self,
        window: ObjectId,
        width: f32,
        height: f32,
    ) -> Scene {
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
pub fn video_frame_revision(engine: &Engine) -> u64 {
    let mut revision = 0u64;
    for id in engine.object_ids() {
        let Ok(QmlValue::Number(slot)) = engine.get_property(id, "__kaniFrameSlot") else {
            continue;
        };
        let slot = slot.round() as u64;
        if let Some(frame) = kani_runtime::state::live_frame(slot) {
            revision = revision
                .wrapping_add(frame.sequence)
                .wrapping_add((frame.sequence.rotate_left(17)) ^ slot);
        }
    }
    revision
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
                        if let Ok(QmlValue::Object(source)) =
                            engine.get_property(id, "sourceItem")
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
        }
    }

    fn build_window(
        &mut self,
        window: ObjectId,
        width: Option<f32>,
        height: Option<f32>,
    ) {
        if self.engine.object(window).is_none() {
            return;
        }
        let explicit_w = self.read_number(window, "width", 0.0).max(0.0) as f32;
        let implicit_w = self.read_number(window, "implicitWidth", 0.0).max(0.0) as f32;
        let explicit_h = self.read_number(window, "height", 0.0).max(0.0) as f32;
        let implicit_h = self.read_number(window, "implicitHeight", 0.0).max(0.0) as f32;
        let w = width
            .filter(|value| *value > 0.0)
            .unwrap_or(if explicit_w > 0.0 { explicit_w } else { implicit_w });
        let h = height
            .filter(|value| *value > 0.0)
            .unwrap_or(if explicit_h > 0.0 { explicit_h } else { implicit_h });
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

        let kind = self.node_kind(object, &type_name);
        let node = self.scene.push_node(parent, kind);
        self.apply_common(node, object);
        if let Some(effect) = self.read_layer_effect(object) {
            self.scene.set_effect(node, Some(effect));
            if let Some(mask) = self.read_mask_def(object) {
                self.scene.set_mask(node, Some(mask));
            }
        }

        let children: Vec<ObjectId> = self.engine.children(object).to_vec();
        for child in children {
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
        let effect = self.read_effect(object);
        self.scene.set_effect(node, Some(effect));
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

    fn push_canvas(
        &mut self,
        parent: Option<NodeId>,
        object: ObjectId,
        depth: usize,
    ) -> NodeId {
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
                        None => RectF { x: 0.0, y: 0.0, width: 0.0, height: 0.0 },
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
                            Some(b) => !(b.x >= rect.x - 0.01
                                && b.y >= rect.y - 0.01
                                && b.right() <= rect.right() + 0.01
                                && b.bottom() <= rect.bottom() + 0.01),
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
        self.scene.set_size(group, canvas_w.max(0.0), canvas_h.max(0.0));
        self.scene
            .set_clip(group, Some(ClipRect::new(clip.x, clip.y, clip.width, clip.height)));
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
                    if let Some(pattern_source) = cv_style_pattern_source(&style, "fillStyle", self.engine) {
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
                        let node = self.scene.push_node(
                            Some(draw_parent),
                            NodeKind::Shape { paths: vec![path] },
                        );
                        self.scene.set_size(node, canvas_w.max(1.0), canvas_h.max(1.0));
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
                let node = self.scene.push_node(
                    Some(draw_parent),
                    NodeKind::Shape { paths: vec![path] },
                );
                self.scene.set_size(node, canvas_w.max(1.0), canvas_h.max(1.0));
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
                if shape.fill.is_none()
                    && shape.fill_gradient.is_none()
                    && shape.stroke.is_none()
                {
                    return;
                }
                let draw_parent = self.canvas_clip_parent(parent, clip, canvas_w, canvas_h);
                let node = self.scene.push_node(
                    Some(draw_parent),
                    NodeKind::Shape { paths: vec![shape] },
                );
                self.scene.set_size(node, canvas_w.max(1.0), canvas_h.max(1.0));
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
                    if kind == "fillText" { "fillStyle" } else { "strokeStyle" },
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
        if let Some(source) = self.read_object_property(object, "sourceItem") {
            if source != object && !self.effect_stack.contains(&source) {
                let allow = self.allow_hidden;
                self.allow_hidden = true;
                if let Some(clone) = self.push_object(Some(node), source, depth + 1) {
                    // Capture the source item's local content (ignore its own
                    // x/y translation), matching ShaderEffectSource texture
                    // semantics.
                    self.scene.set_translation(clone, 0.0, 0.0);
                    self.scene.set_visible(clone, true);
                }
                self.allow_hidden = allow;
            }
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

    fn node_kind(&mut self, object: ObjectId, type_name: &str) -> NodeKind {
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
            "ShaderEffect" => self.read_shader_effect(object),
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

    fn read_shader_effect(&mut self, object: ObjectId) -> NodeKind {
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
        NodeKind::Shader {
            wgsl: wgsl_source,
            uniforms: self.read_shader_uniforms(object),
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
            let value = self
                .engine
                .get_property(object, &uniform.name)
                .ok();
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
            let value = self
                .engine
                .get_property(object, &name)
                .unwrap_or(fallback);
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
                        current = [
                            center[0] + rx * end.cos(),
                            center[1] + ry * end.sin(),
                        ];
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
                Some(Gradient::Radial {
                    center,
                    radius,
                    stops,
                })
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

    fn read_effect(&mut self, object: ObjectId) -> Effect {
        Effect {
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
        }
    }

    fn push_gfx_effect(
        &mut self,
        parent: Option<NodeId>,
        object: ObjectId,
        type_name: &str,
        depth: usize,
    ) -> NodeId {
        if matches!(type_name, "LinearGradient" | "RadialGradient" | "ConicalGradient") {
            return self.push_gfx_gradient(parent, object, type_name);
        }
        let node = self.scene.push_node(parent, NodeKind::Group);
        self.apply_common(node, object);
        let effect = self.read_gfx_effect(object, type_name);
        self.scene.set_effect(node, Some(effect));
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
            if w > 0.0 { w } else { self.read_number(object, "implicitWidth", 0.0).max(0.0) as f32 }
        };
        let height = {
            let h = self.read_number(object, "height", 0.0).max(0.0) as f32;
            if h > 0.0 { h } else { self.read_number(object, "implicitHeight", 0.0).max(0.0) as f32 }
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
                if r > 0.0 { r } else { width.max(height).max(1.0) * 0.5 }
            };
            Gradient::Radial {
                center,
                radius,
                stops,
            }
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

    fn read_gfx_effect(&mut self, object: ObjectId, type_name: &str) -> Effect {
        let mut effect = Effect {
            blur_enabled: false,
            saturation: 1.0,
            ..Default::default()
        };
        match type_name {
            "ColorOverlay" => {
                effect.colorization = 1.0;
                effect.colorization_color = self.read_color(object, "color", Color::WHITE);
            }
            "Colorize" => {
                let hue = self.read_number(object, "hue", 0.0);
                let sat = self.read_number(object, "saturation", 0.0);
                let light = self.read_number(object, "lightness", 0.0);
                let color = if let Ok(QmlValue::String(text)) = self.engine.get_property(object, "color") {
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
                let amount = self.read_number(object, "desaturation", 0.0).clamp(0.0, 1.0) as f32;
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
                let gamma = self.read_number(object, "gamma", 1.0);
                if (gamma - 1.0).abs() > 1e-4 {
                    self.diagnostics.push(format!(
                        "GammaAdjust {object}: gamma={gamma} is not supported by the offscreen effect renderer"
                    ));
                }
            }
            "Levels" => {
                let min_in = self.read_number(object, "minimumInput", 0.0);
                let max_in = self.read_number(object, "maximumInput", 1.0);
                let min_out = self.read_number(object, "minimumOutput", 0.0);
                let max_out = self.read_number(object, "maximumOutput", 1.0);
                if min_in.abs() > 1e-4 || (max_in - 1.0).abs() > 1e-4 || min_out.abs() > 1e-4 || (max_out - 1.0).abs() > 1e-4 {
                    self.diagnostics.push(format!(
                        "Levels {object}: input/output levels are not supported by the offscreen effect renderer"
                    ));
                }
            }
            "Threshold" => {
                self.diagnostics.push(format!(
                    "Threshold {object}: threshold/maskSource processing is not supported by the offscreen effect renderer"
                ));
            }
            "Blend" => {
                let mode = self.read_number(object, "mode", 0.0).round() as i64;
                self.diagnostics.push(format!(
                    "Blend {object}: blend mode {mode} is not supported by the offscreen effect renderer"
                ));
            }
            "DisplacementMap" => {
                self.diagnostics.push(format!(
                    "DisplacementMap {object}: displacement mapping is not supported by the offscreen effect renderer"
                ));
            }
            "Magnifier" => {
                self.diagnostics.push(format!(
                    "Magnifier {object}: magnification is not supported by the offscreen effect renderer"
                ));
            }
            "Perspective" => {
                self.diagnostics.push(format!(
                    "Perspective {object}: perspective transforms are not supported by the offscreen effect renderer"
                ));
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
                self.diagnostics.push(format!(
                    "InnerShadow {object}: inner shadow is approximated as an outer shadow"
                ));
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
                effect.shadow_opacity = if spread > 0.0 { (spread / 2.0).clamp(0.0, 1.0) } else { 1.0 };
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
                let radius = self.read_number(object, "radius", 0.0).max(0.0) as f32;
                let angle = self.read_number(object, "angle", 0.0);
                effect.blur_enabled = radius > 0.0;
                effect.blur = if radius > 0.0 { 1.0 } else { 0.0 };
                effect.blur_max = radius;
                if radius > 0.0 {
                    self.diagnostics.push(format!(
                        "DirectionalBlur {object}: angular blur (angle={angle}) is approximated as an isotropic blur"
                    ));
                }
            }
            "MaskedBlur" => {
                let radius = self.read_number(object, "radius", 0.0).max(0.0) as f32;
                effect.blur_enabled = radius > 0.0;
                effect.blur = if radius > 0.0 { 1.0 } else { 0.0 };
                effect.blur_max = radius;
                self.diagnostics.push(format!(
                    "MaskedBlur {object}: blur mask is ignored; uniform blur applied"
                ));
            }
            "ZoomBlur" => {
                let length = self.read_number(object, "length", 0.0).max(0.0) as f32;
                let radius = self.read_number(object, "samples", 0.0).max(0.0) as f32 * 0.25;
                let max_radius = if length > 0.0 { length } else { radius };
                effect.blur_enabled = max_radius > 0.0;
                effect.blur = if max_radius > 0.0 { 1.0 } else { 0.0 };
                effect.blur_max = max_radius;
                self.diagnostics.push(format!(
                    "ZoomBlur {object}: radial zoom blur is approximated as an isotropic blur"
                ));
            }
            "RadialBlur" => {
                let angle = self.read_number(object, "angle", 0.0).abs();
                let radius = (angle / 10.0).max(0.0) as f32;
                effect.blur_enabled = radius > 0.0;
                effect.blur = if radius > 0.0 { 1.0 } else { 0.0 };
                effect.blur_max = radius;
                self.diagnostics.push(format!(
                    "RadialBlur {object}: radial blur (angle={angle}) is approximated as an isotropic blur"
                ));
            }
            "OpacityMask" => {}
            _ => {}
        }
        effect
    }

    fn read_layer_effect(&mut self, object: ObjectId) -> Option<Effect> {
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
            self.scene.set_rounded_clip(
                node,
                Some(ClipRect::full(width, height)),
                clip_radius,
            );
        }
    }

    fn read_border(&mut self, object: ObjectId) -> Option<Border> {
        let group = self.read_object_property(object, "border")?;
        let width = self.read_number(group, "width", 0.0).max(0.0) as f32;
        if width <= 0.0 {
            return None;
        }
        let color = self.read_color(group, "color", Color::BLACK);
        Some(Border::new(width, color))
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
        let Some(font) = self.read_object_property(object, "font") else {
            return style;
        };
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
            | "VideoOutput"
            | "VideoFrameRelay"
            | "AudioOutput"
            | "AudioInput"
            | "SoundEffect"
            | "MediaMetaData"
            | "MenuItem"
            | "MenuSeparator"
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
            if *b { 1.0 } else { 0.0 }
        }
        _ => default,
    }
}

#[inline]
fn cv_map_bool(map: &std::collections::BTreeMap<String, QmlValue>, key: &str, default: bool) -> bool {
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
    [
        m[0] * x + m[2] * y + m[4],
        m[1] * x + m[3] * y + m[5],
    ]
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
    RectF { x: min_x, y: min_y, width: max_x - min_x, height: max_y - min_y }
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
        "radial" if coords.len() >= 6 => Some(Gradient::Radial {
            center: [coords[3], coords[4]],
            radius: coords[5].max(coords[2]).max(1.0),
            stops,
        }),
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
        Gradient::Linear { stops, .. } | Gradient::Radial { stops, .. } => stops
            .first()
            .map(|s| s.color)
            .unwrap_or(Color::BLACK),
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

fn cv_build_shape_path(
    ops: &[QmlValue],
    m: [f32; 6],
) -> ShapePath {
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
                path.commands.push(PathCommand::MoveTo(canvas_transform(p[0], p[1])));
            }
            "lineTo" => {
                let p = [
                    cv_map_num(map, "x", 0.0) as f32,
                    cv_map_num(map, "y", 0.0) as f32,
                ];
                path.commands.push(PathCommand::LineTo(canvas_transform(p[0], p[1])));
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
                let start_pt = [
                    cx + rx * start.cos(),
                    cy + ry * start.sin(),
                ];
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
                let end_pt = [
                    cx + rx * end.cos(),
                    cy + ry * end.sin(),
                ];
                current = end_pt;
            }
            "arcTo" => {
                let p = [
                    cv_map_num(map, "x1", 0.0) as f32,
                    cv_map_num(map, "y1", 0.0) as f32,
                ];
                path.commands.push(PathCommand::LineTo(canvas_transform(p[0], p[1])));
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
