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

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use kani_render::{
    Border, ClipRect, Color, Effect, Gradient, GradientStop, HorizontalAlignment, ImageData,
    ImageFit, ImageSource, LineCap, LineJoin, NodeId, NodeKind, PathCommand, Scene, ShapePath,
    Stroke, TextElideMode, TextStyle, TextWrapMode, VerticalAlignment,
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
}

impl<'a> SceneBuilder<'a> {
    fn new(
        engine: &'a Engine,
        base_dir: Option<&'a Path>,
        video_frames: &'a HashMap<String, (ImageData, u64)>,
        exclude_windows: bool,
    ) -> Self {
        let mut layer_groups = HashMap::new();
        for id in engine.object_ids() {
            if let Some(obj) = engine.object(id) {
                if obj.type_name == "layer" {
                    if let Some(parent) = obj.parent {
                        layer_groups.insert(parent, id);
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
        if is_non_visual_type(&type_name) {
            return None;
        }
        if type_name == "MultiEffect" {
            return Some(self.push_multi_effect(parent, object, depth));
        }

        let kind = self.node_kind(object, &type_name);
        let node = self.scene.push_node(parent, kind);
        self.apply_common(node, object);
        if let Some(effect) = self.read_layer_effect(object) {
            self.scene.set_effect(node, Some(effect));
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
            "Text" => {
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
        let source = if !wgsl_prop.trim().is_empty() {
            wgsl_prop
        } else {
            shader_source
        };
        if source.trim().is_empty() {
            if !fragment.trim().is_empty() || !vertex.trim().is_empty() {
                self.diagnostics.push(format!(
                    "ShaderEffect {object}: GLSL/QSB shaders (vertex '{vertex}', fragment '{fragment}') are not supported; provide WGSL via wgsl or shaderSource"
                ));
            }
            return NodeKind::Group;
        }
        if looks_like_glsl(&source) {
            self.diagnostics.push(format!(
                "ShaderEffect {object}: GLSL shaderSource is not supported; provide a complete WGSL module via wgsl or shaderSource"
            ));
            return NodeKind::Group;
        }
        NodeKind::Shader {
            wgsl: source,
            uniforms: self.read_shader_uniforms(object),
        }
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
                Some(Stroke {
                    width: stroke_width,
                    color: stroke_color,
                    cap: match cap_style {
                        2 => LineCap::Round,
                        1 => LineCap::Square,
                        _ => LineCap::Flat,
                    },
                    join: match join_style {
                        2 => LineJoin::Round,
                        1 => LineJoin::Bevel,
                        _ => LineJoin::Miter,
                    },
                })
            } else {
                None
            };
            let fill = if fill_gradient.is_none() && fill_color.a > 0.0 {
                Some(fill_color)
            } else {
                None
            };
            paths.push(ShapePath {
                start,
                commands,
                fill,
                fill_gradient,
                stroke,
            });
        }
        paths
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
            self.scene.set_clip(node, Some(ClipRect::full(width, height)));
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
            | "Canvas"
    )
}

fn looks_like_glsl(source: &str) -> bool {
    let lower = source.to_ascii_lowercase();
    if lower.contains("fn ") || lower.contains("var<") || lower.contains("@fragment") {
        return false;
    }
    lower.contains("void main")
        || lower.contains("#version")
        || lower.contains("gl_fragcolor")
        || lower.contains("gl_position")
        || (lower.contains("uniform ") && lower.contains('{'))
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
