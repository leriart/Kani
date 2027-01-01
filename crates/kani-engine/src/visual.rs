// SPDX-License-Identifier: AGPL-3.0-only
//! QML visual type metadata for the Rust engine.
//!
//! `qml-runtime` is deliberately headless and only ships the built-in types
//! needed for bindings, timers, animations and containers. The engine layer
//! adds the QtQuick visual types (`Item`, `Rectangle`, `Text`, `Image`,
//! `ShaderEffect`), `QtQuick.Shapes` types, gradients, `MultiEffect`,
//! multimedia placeholders (`Video`, `AnimatedImage`, `MediaPlayer`,
//! `VideoOutput`) and `Canvas` on top of those registrations so real QML
//! documents parse without lenient "unknown type" diagnostics and expose
//! typed properties.

use qml_runtime::{Engine, QmlValue, TypeMetadata};
use qml_syntax::PropertyKind;

fn visual_base(metadata: TypeMetadata) -> TypeMetadata {
    metadata
        .with_property("x", PropertyKind::Real, QmlValue::Number(0.0))
        .with_property("y", PropertyKind::Real, QmlValue::Number(0.0))
        .with_property("width", PropertyKind::Real, QmlValue::Number(0.0))
        .with_property("height", PropertyKind::Real, QmlValue::Number(0.0))
        .with_property("implicitWidth", PropertyKind::Real, QmlValue::Number(0.0))
        .with_property("implicitHeight", PropertyKind::Real, QmlValue::Number(0.0))
        .with_property("z", PropertyKind::Real, QmlValue::Number(0.0))
        .with_property("opacity", PropertyKind::Real, QmlValue::Number(1.0))
        .with_property("visible", PropertyKind::Bool, QmlValue::Bool(true))
        .with_property("enabled", PropertyKind::Bool, QmlValue::Bool(true))
        .with_property("rotation", PropertyKind::Real, QmlValue::Number(0.0))
        .with_property("scale", PropertyKind::Real, QmlValue::Number(1.0))
        .with_property("clip", PropertyKind::Bool, QmlValue::Bool(false))
        .with_default_property("data")
}

/// Register the visual types in an engine.
///
/// Note: grouped properties (`border.width`, `font.pixelSize`, `layer.effect`,
/// ...) are intentionally dynamic/undeclared; `qml-runtime` creates synthetic
/// group objects that the bridge reads back through its object/parent arms.
pub fn register_visual_types(engine: &mut Engine) {
    let item = visual_base(TypeMetadata::new("Item"));
    engine.register_type(item);

    let rectangle = visual_base(TypeMetadata::new("Rectangle"))
        .with_property("color", PropertyKind::String, QmlValue::String("white".into()))
        .with_property("radius", PropertyKind::Real, QmlValue::Number(0.0))
        .with_property("antialiasing", PropertyKind::Bool, QmlValue::Bool(true))
        .with_property("gradient", PropertyKind::Var, QmlValue::Null);
    engine.register_type(rectangle);

    let text = visual_base(TypeMetadata::new("Text"))
        .with_property("text", PropertyKind::String, QmlValue::String(String::new()))
        .with_property("color", PropertyKind::String, QmlValue::String("black".into()))
        .with_property("wrapMode", PropertyKind::Int, QmlValue::Number(0.0))
        .with_property("elide", PropertyKind::Int, QmlValue::Number(0.0))
        .with_property(
            "horizontalAlignment",
            PropertyKind::Int,
            QmlValue::Number(0.0),
        )
        .with_property("verticalAlignment", PropertyKind::Int, QmlValue::Number(32.0))
        .with_property("maximumLineCount", PropertyKind::Int, QmlValue::Number(0.0))
        .with_property("textFormat", PropertyKind::Int, QmlValue::Number(0.0))
        .with_property("lineHeight", PropertyKind::Real, QmlValue::Number(1.0));
    engine.register_type(text);

    let image_base = |name: &str| {
        visual_base(TypeMetadata::new(name))
            .with_property("source", PropertyKind::String, QmlValue::String(String::new()))
            .with_property("fillMode", PropertyKind::Int, QmlValue::Number(0.0))
            .with_property("asynchronous", PropertyKind::Bool, QmlValue::Bool(false))
            .with_property("cache", PropertyKind::Bool, QmlValue::Bool(true))
            .with_property("smooth", PropertyKind::Bool, QmlValue::Bool(true))
            .with_property("mipmap", PropertyKind::Bool, QmlValue::Bool(false))
            .with_property("status", PropertyKind::Int, QmlValue::Number(0.0))
            .with_property("paintedWidth", PropertyKind::Real, QmlValue::Number(0.0))
            .with_property("paintedHeight", PropertyKind::Real, QmlValue::Number(0.0))
    };
    engine.register_type(image_base("Image"));
    let animated = image_base("AnimatedImage")
        .with_property("playing", PropertyKind::Bool, QmlValue::Bool(true))
        .with_property("paused", PropertyKind::Bool, QmlValue::Bool(false))
        .with_property("loops", PropertyKind::Int, QmlValue::Number(1.0))
        .with_property("speed", PropertyKind::Real, QmlValue::Number(1.0))
        .with_property("currentFrame", PropertyKind::Int, QmlValue::Number(0.0))
        .with_property("frameCount", PropertyKind::Int, QmlValue::Number(0.0))
        .with_signal("currentFrameChanged", &[])
        .with_signal("frameCountChanged", &[])
        .with_signal("playingChanged", &[])
        .with_signal("pausedChanged", &[])
        .with_signal("loopsChanged", &[])
        .with_signal("statusChanged", &[])
        .with_signal("frameChanged", &[]);
    engine.register_type(animated);

    let shader = visual_base(TypeMetadata::new("ShaderEffect"))
        .with_property("wgsl", PropertyKind::String, QmlValue::String(String::new()))
        .with_property(
            "shaderSource",
            PropertyKind::String,
            QmlValue::String(String::new()),
        )
        .with_property(
            "vertexShader",
            PropertyKind::String,
            QmlValue::String(String::new()),
        )
        .with_property(
            "fragmentShader",
            PropertyKind::String,
            QmlValue::String(String::new()),
        )
        .with_property("source", PropertyKind::Var, QmlValue::Null);
    engine.register_type(shader);
    let shader_source = visual_base(TypeMetadata::new("ShaderEffectSource"))
        .with_property("sourceItem", PropertyKind::Var, QmlValue::Null)
        .with_property("hideSource", PropertyKind::Bool, QmlValue::Bool(false))
        .with_property("live", PropertyKind::Bool, QmlValue::Bool(true))
        .with_property("recursive", PropertyKind::Bool, QmlValue::Bool(false))
        .with_property("textureSize", PropertyKind::Var, QmlValue::Undefined)
        .with_property("smooth", PropertyKind::Bool, QmlValue::Bool(true))
        .with_property("wrapMode", PropertyKind::Int, QmlValue::Number(0.0))
        .with_property("format", PropertyKind::Int, QmlValue::Number(0.0))
        .with_method("update", &[], "Refresh a non-live capture")
        .with_method("scheduleUpdate", &[], "Schedule a capture refresh")
        .with_signal("update", &[]);
    engine.register_type(shader_source);
    engine.register_native_factory("ShaderEffectSource", |engine, object| {
        engine.add_native_property(
            object,
            "__kaniCaptureGen",
            PropertyKind::Int,
            QmlValue::Number(0.0),
            false,
        );
        for method in ["update", "scheduleUpdate"] {
            engine.register_native_method(object, method, |engine, object, _args| {
                let generation = match engine.get_property(object, "__kaniCaptureGen") {
                    Ok(QmlValue::Number(n)) => n.max(0.0).round() as u64 + 1,
                    _ => 1,
                };
                let _ = engine.set_property(
                    object,
                    "__kaniCaptureGen",
                    QmlValue::Number(generation as f64),
                );
                let _ = engine.emit_signal_now(object, "update", Vec::new());
                Ok(QmlValue::Undefined)
            });
        }
    });

    // ---- Gradients --------------------------------------------------------
    let gradient = TypeMetadata::new("Gradient")
        .with_property("orientation", PropertyKind::Int, QmlValue::Number(0.0))
        .with_default_property("data");
    engine.register_type(gradient);
    let stop = TypeMetadata::new("GradientStop")
        .with_property("position", PropertyKind::Real, QmlValue::Number(0.0))
        .with_property("color", PropertyKind::String, QmlValue::String("black".into()));
    engine.register_type(stop);
    let linear = TypeMetadata::new("LinearGradient")
        .with_property("x1", PropertyKind::Real, QmlValue::Number(0.0))
        .with_property("y1", PropertyKind::Real, QmlValue::Number(0.0))
        .with_property("x2", PropertyKind::Real, QmlValue::Number(0.0))
        .with_property("y2", PropertyKind::Real, QmlValue::Number(0.0))
        .with_default_property("data");
    engine.register_type(linear);
    let radial = TypeMetadata::new("RadialGradient")
        .with_property("centerX", PropertyKind::Real, QmlValue::Number(0.0))
        .with_property("centerY", PropertyKind::Real, QmlValue::Number(0.0))
        .with_property("centerRadius", PropertyKind::Real, QmlValue::Number(0.0))
        .with_property("focalX", PropertyKind::Real, QmlValue::Number(0.0))
        .with_property("focalY", PropertyKind::Real, QmlValue::Number(0.0))
        .with_property("focalRadius", PropertyKind::Real, QmlValue::Number(0.0))
        .with_default_property("data");
    engine.register_type(radial);

    // ---- QtQuick.Shapes ---------------------------------------------------
    let shape = visual_base(TypeMetadata::new("Shape"))
        .with_property("antialiasing", PropertyKind::Bool, QmlValue::Bool(true))
        .with_property("smooth", PropertyKind::Bool, QmlValue::Bool(false))
        .with_property(
            "preferredRendererType",
            PropertyKind::Int,
            QmlValue::Number(2.0),
        )
        .with_property("containsMode", PropertyKind::Int, QmlValue::Number(0.0));
    engine.register_type(shape);

    let shape_path = TypeMetadata::new("ShapePath")
        .with_property("fillColor", PropertyKind::String, QmlValue::String("white".into()))
        .with_property(
            "strokeColor",
            PropertyKind::String,
            QmlValue::String("transparent".into()),
        )
        .with_property("strokeWidth", PropertyKind::Real, QmlValue::Number(1.0))
        .with_property("startX", PropertyKind::Real, QmlValue::Number(0.0))
        .with_property("startY", PropertyKind::Real, QmlValue::Number(0.0))
        .with_property("capStyle", PropertyKind::Int, QmlValue::Number(0.0))
        .with_property("joinStyle", PropertyKind::Int, QmlValue::Number(0.0))
        .with_property("fillRule", PropertyKind::Int, QmlValue::Number(0.0))
        .with_property("fillGradient", PropertyKind::Var, QmlValue::Null)
        .with_default_property("data");
    engine.register_type(shape_path);

    let path_line = TypeMetadata::new("PathLine")
        .with_property("x", PropertyKind::Real, QmlValue::Number(0.0))
        .with_property("y", PropertyKind::Real, QmlValue::Number(0.0));
    engine.register_type(path_line);
    let path_move = TypeMetadata::new("PathMove")
        .with_property("x", PropertyKind::Real, QmlValue::Number(0.0))
        .with_property("y", PropertyKind::Real, QmlValue::Number(0.0));
    engine.register_type(path_move);
    let path_arc = TypeMetadata::new("PathArc")
        .with_property("x", PropertyKind::Real, QmlValue::Number(0.0))
        .with_property("y", PropertyKind::Real, QmlValue::Number(0.0))
        .with_property("radiusX", PropertyKind::Real, QmlValue::Number(0.0))
        .with_property("radiusY", PropertyKind::Real, QmlValue::Number(0.0))
        .with_property("direction", PropertyKind::Int, QmlValue::Number(2.0))
        .with_property("useLargeArc", PropertyKind::Bool, QmlValue::Bool(false));
    engine.register_type(path_arc);
    let path_angle_arc = TypeMetadata::new("PathAngleArc")
        .with_property("centerX", PropertyKind::Real, QmlValue::Number(0.0))
        .with_property("centerY", PropertyKind::Real, QmlValue::Number(0.0))
        .with_property("radiusX", PropertyKind::Real, QmlValue::Number(0.0))
        .with_property("radiusY", PropertyKind::Real, QmlValue::Number(0.0))
        .with_property("startAngle", PropertyKind::Real, QmlValue::Number(0.0))
        .with_property("sweepAngle", PropertyKind::Real, QmlValue::Number(0.0));
    engine.register_type(path_angle_arc);
    let path_polyline = TypeMetadata::new("PathPolyline")
        .with_property("path", PropertyKind::Var, QmlValue::Array(Vec::new()));
    engine.register_type(path_polyline);
    let path_svg = TypeMetadata::new("PathSvg")
        .with_property("path", PropertyKind::String, QmlValue::String(String::new()));
    engine.register_type(path_svg);
    let path_cubic = TypeMetadata::new("PathCubic")
        .with_property("x", PropertyKind::Real, QmlValue::Number(0.0))
        .with_property("y", PropertyKind::Real, QmlValue::Number(0.0))
        .with_property("control1X", PropertyKind::Real, QmlValue::Number(0.0))
        .with_property("control1Y", PropertyKind::Real, QmlValue::Number(0.0))
        .with_property("control2X", PropertyKind::Real, QmlValue::Number(0.0))
        .with_property("control2Y", PropertyKind::Real, QmlValue::Number(0.0));
    engine.register_type(path_cubic);
    let path_quad = TypeMetadata::new("PathQuad")
        .with_property("x", PropertyKind::Real, QmlValue::Number(0.0))
        .with_property("y", PropertyKind::Real, QmlValue::Number(0.0))
        .with_property("controlX", PropertyKind::Real, QmlValue::Number(0.0))
        .with_property("controlY", PropertyKind::Real, QmlValue::Number(0.0));
    engine.register_type(path_quad);

    // ---- QtQuick.Effects --------------------------------------------------
    let multi_effect = visual_base(TypeMetadata::new("MultiEffect"))
        .with_property("source", PropertyKind::Var, QmlValue::Null)
        .with_property("blurEnabled", PropertyKind::Bool, QmlValue::Bool(true))
        .with_property("blur", PropertyKind::Real, QmlValue::Number(0.0))
        .with_property("blurMax", PropertyKind::Real, QmlValue::Number(32.0))
        .with_property("shadowEnabled", PropertyKind::Bool, QmlValue::Bool(false))
        .with_property("shadowColor", PropertyKind::String, QmlValue::String("black".into()))
        .with_property("shadowOpacity", PropertyKind::Real, QmlValue::Number(1.0))
        .with_property("shadowBlur", PropertyKind::Real, QmlValue::Number(0.0))
        .with_property(
            "shadowHorizontalOffset",
            PropertyKind::Real,
            QmlValue::Number(0.0),
        )
        .with_property(
            "shadowVerticalOffset",
            PropertyKind::Real,
            QmlValue::Number(0.0),
        )
        .with_property("brightness", PropertyKind::Real, QmlValue::Number(0.0))
        .with_property("contrast", PropertyKind::Real, QmlValue::Number(0.0))
        .with_property("saturation", PropertyKind::Real, QmlValue::Number(1.0))
        .with_property("colorization", PropertyKind::Real, QmlValue::Number(0.0))
        .with_property(
            "colorizationColor",
            PropertyKind::String,
            QmlValue::String("white".into()),
        )
        .with_property("maskEnabled", PropertyKind::Bool, QmlValue::Bool(false))
        .with_property("maskSource", PropertyKind::Var, QmlValue::Null)
        .with_property("autoPaddingEnabled", PropertyKind::Bool, QmlValue::Bool(true));
    engine.register_type(multi_effect);

    // ---- Multimedia placeholders -----------------------------------------
    let media_signals: &[(&str, &[&str])] = &[
        ("positionChanged", &[]),
        ("durationChanged", &[]),
        ("mediaStatusChanged", &[]),
        ("playbackStateChanged", &[]),
        ("errorOccurred", &["error", "errorString"]),
        ("errorChanged", &[]),
        ("playingChanged", &[]),
        ("pausedChanged", &[]),
        ("hasVideoChanged", &[]),
        ("hasAudioChanged", &[]),
        ("loopsChanged", &[]),
        ("loopCountChanged", &[]),
        ("volumeChanged", &[]),
        ("mutedChanged", &[]),
        ("playbackRateChanged", &[]),
        ("statusChanged", &[]),
        ("frameChanged", &[]),
    ];
    let add_media_signals = |mut meta: TypeMetadata| {
        for (signal, params) in media_signals {
            meta = meta.with_signal(*signal, params);
        }
        meta
    };
    let add_media_methods = |meta: TypeMetadata| {
        meta.with_method("play", &[], "Start playback")
            .with_method("pause", &[], "Pause playback")
            .with_method("stop", &[], "Stop playback")
            .with_method("setPosition", &["position"], "Seek to an absolute position")
            .with_method("seek", &["offset"], "Seek by a relative offset")
            .with_method("togglePlayback", &[], "Toggle play/pause")
    };

    let video = add_media_methods(add_media_signals(
        visual_base(TypeMetadata::new("Video"))
            .with_property("source", PropertyKind::String, QmlValue::String(String::new()))
            .with_property("fillMode", PropertyKind::Int, QmlValue::Number(0.0))
            .with_property("loops", PropertyKind::Int, QmlValue::Number(1.0))
            .with_property("muted", PropertyKind::Bool, QmlValue::Bool(false))
            .with_property("autoPlay", PropertyKind::Bool, QmlValue::Bool(false))
            .with_property("playing", PropertyKind::Bool, QmlValue::Bool(false))
            .with_property("paused", PropertyKind::Bool, QmlValue::Bool(false))
            .with_property("volume", PropertyKind::Real, QmlValue::Number(1.0))
            .with_property("position", PropertyKind::Real, QmlValue::Number(0.0))
            .with_property("duration", PropertyKind::Real, QmlValue::Number(0.0))
            .with_property("playbackState", PropertyKind::Int, QmlValue::Number(0.0))
            .with_property("mediaStatus", PropertyKind::Int, QmlValue::Number(0.0))
            .with_property("status", PropertyKind::Int, QmlValue::Number(0.0))
            .with_property("error", PropertyKind::Int, QmlValue::Number(0.0))
            .with_property("errorString", PropertyKind::String, QmlValue::String(String::new()))
            .with_property("hasVideo", PropertyKind::Bool, QmlValue::Bool(false))
            .with_property("hasAudio", PropertyKind::Bool, QmlValue::Bool(false))
            .with_property("playbackRate", PropertyKind::Real, QmlValue::Number(1.0))
            .with_property("loopCount", PropertyKind::Int, QmlValue::Number(0.0)),
    ));
    engine.register_type(video);

    let video_output = visual_base(TypeMetadata::new("VideoOutput"))
        .with_property("fillMode", PropertyKind::Int, QmlValue::Number(0.0))
        .with_property("source", PropertyKind::Var, QmlValue::Null)
        .with_property("sourceRect", PropertyKind::Var, QmlValue::Null)
        .with_property("orientation", PropertyKind::Int, QmlValue::Number(0.0))
        .with_property("videoSink", PropertyKind::Var, QmlValue::Undefined)
        .with_signal("frameChanged", &[])
        .with_signal("sourceChanged", &[]);
    engine.register_type(video_output);

    let media_player = add_media_methods(add_media_signals(
        TypeMetadata::new("MediaPlayer")
            .with_property("source", PropertyKind::String, QmlValue::String(String::new()))
            .with_property("videoOutput", PropertyKind::Var, QmlValue::Null)
            .with_property("audioOutput", PropertyKind::Var, QmlValue::Null)
            .with_property("loops", PropertyKind::Int, QmlValue::Number(1.0))
            .with_property("autoPlay", PropertyKind::Bool, QmlValue::Bool(false))
            .with_property("playing", PropertyKind::Bool, QmlValue::Bool(false))
            .with_property("paused", PropertyKind::Bool, QmlValue::Bool(false))
            .with_property("playbackState", PropertyKind::Int, QmlValue::Number(0.0))
            .with_property("mediaStatus", PropertyKind::Int, QmlValue::Number(0.0))
            .with_property("status", PropertyKind::Int, QmlValue::Number(0.0))
            .with_property("error", PropertyKind::Int, QmlValue::Number(0.0))
            .with_property("errorString", PropertyKind::String, QmlValue::String(String::new()))
            .with_property("volume", PropertyKind::Real, QmlValue::Number(1.0))
            .with_property("muted", PropertyKind::Bool, QmlValue::Bool(false))
            .with_property("position", PropertyKind::Int, QmlValue::Number(0.0))
            .with_property("duration", PropertyKind::Int, QmlValue::Number(0.0))
            .with_property("hasVideo", PropertyKind::Bool, QmlValue::Bool(false))
            .with_property("hasAudio", PropertyKind::Bool, QmlValue::Bool(false))
            .with_property("playbackRate", PropertyKind::Real, QmlValue::Number(1.0))
            .with_property("loopCount", PropertyKind::Int, QmlValue::Number(0.0)),
    ));
    engine.register_type(media_player);

    let relay = visual_base(TypeMetadata::new("VideoFrameRelay"))
        .with_property("source", PropertyKind::Var, QmlValue::Null)
        .with_property("sink", PropertyKind::Var, QmlValue::Null)
        .with_property("paused", PropertyKind::Bool, QmlValue::Bool(false))
        .with_property("maxFps", PropertyKind::Real, QmlValue::Number(30.0))
        .with_property("ready", PropertyKind::Bool, QmlValue::Bool(false))
        .with_signal("readyChanged", &[])
        .with_signal("frameChanged", &[])
        .with_signal("sourceChanged", &[]);
    engine.register_type(relay);

    // ---- Canvas 2D --------------------------------------------------------
    let canvas = visual_base(TypeMetadata::new("Canvas"))
        .with_property("antialiasing", PropertyKind::Bool, QmlValue::Bool(false))
        .with_property("renderTarget", PropertyKind::Int, QmlValue::Number(0.0))
        .with_property("renderStrategy", PropertyKind::Int, QmlValue::Number(0.0))
        .with_property("tileSize", PropertyKind::Real, QmlValue::Number(0.0))
        .with_property("canvasSize", PropertyKind::Var, QmlValue::Undefined)
        .with_property("available", PropertyKind::Bool, QmlValue::Bool(false))
        .with_property("isDirty", PropertyKind::Bool, QmlValue::Bool(false))
        .with_signal("paint", &[])
        .with_signal("paintRequested", &[])
        .with_method("requestPaint", &[], "Request repaint")
        .with_method("markDirty", &["rect"], "Mark a dirty region")
        .with_method("getContext", &["contextId"], "Return the Canvas 2D context")
        .with_method("requestAnimationFrame", &["callback"], "Schedule a frame callback")
        .with_method("cancelAnimationFrame", &["id"], "Cancel a frame callback");
    engine.register_type(canvas);

    let mouse_area = visual_base(TypeMetadata::new("MouseArea"))
        .with_property("acceptedButtons", PropertyKind::Int, QmlValue::Number(1.0));
    engine.register_type(mouse_area);

    // ---- Views and flickable ---------------------------------------------
    let flickable = visual_base(TypeMetadata::new("Flickable"))
        .with_property("contentWidth", PropertyKind::Real, QmlValue::Number(0.0))
        .with_property("contentHeight", PropertyKind::Real, QmlValue::Number(0.0))
        .with_property("contentX", PropertyKind::Real, QmlValue::Number(0.0))
        .with_property("contentY", PropertyKind::Real, QmlValue::Number(0.0))
        .with_property("boundsBehavior", PropertyKind::Int, QmlValue::Number(0.0))
        .with_property("flickableDirection", PropertyKind::Int, QmlValue::Number(0.0))
        .with_property("interactive", PropertyKind::Bool, QmlValue::Bool(true))
        .with_property("flicking", PropertyKind::Bool, QmlValue::Bool(false))
        .with_property("moving", PropertyKind::Bool, QmlValue::Bool(false))
        .with_property("clip", PropertyKind::Bool, QmlValue::Bool(true));
    engine.register_type(flickable);
    for view_type in ["ListView", "GridView"] {
        if let Some(existing) = engine.types().get(view_type).cloned() {
            let mut meta = existing;
            if let Some(prop) = meta.properties.iter_mut().find(|p| p.name == "clip") {
                prop.default = QmlValue::Bool(true);
            } else {
                meta.properties.push(qml_runtime::PropertyMeta {
                    name: "clip".into(),
                    kind: PropertyKind::Bool,
                    default: QmlValue::Bool(true),
                    readonly: false,
                });
            }
            engine.register_type(meta);
        }
    }
}

/// Return a fresh lenient engine pre-populated with the visual types.
pub fn new_visual_engine() -> Engine {
    let mut engine = Engine::new_lenient();
    register_visual_types(&mut engine);
    kani_runtime::types::install_canvas_hooks(&mut engine);
    kani_runtime::qt_controls::install_controls(&mut engine);
    kani_runtime::widgets::install_widget_types(&mut engine);
    kani_runtime::widgets::install_widget_hooks_headless(&mut engine);
    kani_runtime::qt_effects::install_effect_types(&mut engine);
    kani_runtime::qt_multimedia::install_multimedia(&mut engine);
    kani_runtime::qt_kirigami::install_kirigami(&mut engine);
    engine
}
