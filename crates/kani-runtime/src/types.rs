//! Registration of every QML type/enum namespace needed by Kabuto Shell.
//!
//! Types registered here are metadata-only unless a module installs native
//! factories/methods on top of them. Existing metadata from `kani-shell` and
//! `qml-runtime` is extended in place so builtin behaviors (Repeater,
//! Layout, Timer, ...) are preserved.

use std::collections::BTreeMap;

use qml_runtime::{Engine, QmlValue, TypeMetadata};
use qml_syntax::PropertyKind;

pub fn coerce_kind(kind: PropertyKind) -> QmlValue {
    QmlValue::default_for_kind(kind)
}

pub fn add_prop(
    meta: &mut TypeMetadata,
    name: &str,
    kind: PropertyKind,
    default: QmlValue,
    readonly: bool,
) {
    if let Some(existing) = meta.properties.iter_mut().find(|p| p.name == name) {
        existing.kind = kind;
        existing.default = default;
        existing.readonly = readonly;
    } else {
        meta.properties.push(qml_runtime::PropertyMeta {
            name: name.to_string(),
            kind,
            default,
            readonly,
        });
    }
}

pub fn ensure_type(engine: &mut Engine, name: &str) -> TypeMetadata {
    engine
        .types()
        .get(name)
        .cloned()
        .unwrap_or_else(|| TypeMetadata::new(name))
}

pub fn with_props(
    engine: &mut Engine,
    name: &str,
    props: &[(&str, PropertyKind, QmlValue)],
) {
    mutate_type(engine, name, |meta| {
        for (prop, kind, default) in props {
            if meta.property(prop).is_none() {
                add_prop(meta, prop, *kind, default.clone(), false);
            }
        }
    });
}

pub fn mutate_type<F: FnOnce(&mut TypeMetadata)>(engine: &mut Engine, name: &str, f: F) {
    let mut meta = ensure_type(engine, name);
    f(&mut meta);
    engine.register_type(meta);
}

pub fn new_type<F: FnOnce(&mut TypeMetadata)>(engine: &mut Engine, name: &str, f: F) {
    let mut meta = TypeMetadata::new(name);
    f(&mut meta);
    engine.register_type(meta);
}

pub fn enum_map(entries: &[(&str, f64)]) -> QmlValue {
    let mut map = BTreeMap::new();
    for (key, value) in entries {
        map.insert((*key).to_string(), QmlValue::Number(*value));
    }
    QmlValue::Map(map)
}

pub fn install_enum(engine: &mut Engine, name: &str, entries: &[(&str, f64)]) {
    engine.install_global_value(name, enum_map(entries));
}

fn item_common(meta: &mut TypeMetadata) {
    for (name, kind, default) in [
        ("x", PropertyKind::Real, QmlValue::Number(0.0)),
        ("y", PropertyKind::Real, QmlValue::Number(0.0)),
        ("width", PropertyKind::Real, QmlValue::Number(0.0)),
        ("height", PropertyKind::Real, QmlValue::Number(0.0)),
        ("implicitWidth", PropertyKind::Real, QmlValue::Number(0.0)),
        ("implicitHeight", PropertyKind::Real, QmlValue::Number(0.0)),
        ("z", PropertyKind::Real, QmlValue::Number(0.0)),
        ("opacity", PropertyKind::Real, QmlValue::Number(1.0)),
        ("scale", PropertyKind::Real, QmlValue::Number(1.0)),
        ("rotation", PropertyKind::Real, QmlValue::Number(0.0)),
        ("visible", PropertyKind::Bool, QmlValue::Bool(true)),
        ("enabled", PropertyKind::Bool, QmlValue::Bool(true)),
        ("clip", PropertyKind::Bool, QmlValue::Bool(false)),
        ("focus", PropertyKind::Bool, QmlValue::Bool(false)),
        ("activeFocus", PropertyKind::Bool, QmlValue::Bool(false)),
        (
            "activeFocusOnTab",
            PropertyKind::Bool,
            QmlValue::Bool(false),
        ),
        (
            "transformOrigin",
            PropertyKind::Int,
            QmlValue::Number(0.0),
        ),
        (
            "objectName",
            PropertyKind::String,
            QmlValue::String(String::new()),
        ),
        ("data", PropertyKind::List, QmlValue::Array(Vec::new())),
        ("children", PropertyKind::List, QmlValue::Array(Vec::new())),
        (
            "childrenRect",
            PropertyKind::Var,
            {
                let mut rect = BTreeMap::new();
                rect.insert("x".into(), QmlValue::Number(0.0));
                rect.insert("y".into(), QmlValue::Number(0.0));
                rect.insert("width".into(), QmlValue::Number(0.0));
                rect.insert("height".into(), QmlValue::Number(0.0));
                QmlValue::Map(rect)
            },
        ),
        ("transform", PropertyKind::List, QmlValue::Array(Vec::new())),
        ("layer", PropertyKind::Var, QmlValue::Undefined),
    ] {
        if meta.property(name).is_none() {
            add_prop(meta, name, kind, default, false);
        }
    }
}

fn item_visual_type(engine: &mut Engine, name: &str) {
    mutate_type(engine, name, |meta| {
        item_common(meta);
        if meta.default_property.is_none() {
            meta.default_property = Some("data".into());
        }
    });
}

pub fn register_qtquick_types(engine: &mut Engine) {
    // QtObject / Item base types.
    mutate_type(engine, "QtObject", |meta| {
        add_prop(
            meta,
            "objectName",
            PropertyKind::String,
            QmlValue::String(String::new()),
            false,
        );
        if meta.default_property.is_none() {
            meta.default_property = Some("data".into());
        }
    });
    item_visual_type(engine, "Item");
    for name in [
        "Rectangle",
        "Text",
        "Image",
        "AnimatedImage",
        "MouseArea",
        "Flickable",
        "FocusScope",
        "Column",
        "Row",
        "Grid",
        "Flow",
        "GridLayout",
        "ListView",
        "GridView",
        "Canvas",
        "ShaderEffect",
        "ShaderEffectSource",
        "MultiEffect",
        "Shape",
        "ShapePath",
        "PathArc",
        "PathLine",
        "PathPolyline",
        "PathSvg",
        "PathAngleArc",
        "PathMove",
        "PathCubic",
        "PathQuad",
        "ClippingRectangle",
        "IconImage",
        "SystemClock",
        "VideoOutput",
        "MediaPlayer",
        "Gradient",
        "GradientStop",
        "LinearGradient",
        "RadialGradient",
        "TextInput",
        "TextMetrics",
        "FontLoader",
        "FontMetrics",
        "IntValidator",
        "Matrix4x4",
        "Translate",
        "Scale",
        "FrameAnimation",
        "PauseAnimation",
        "RotationAnimation",
        "OpacityAnimator",
        "RotationAnimator",
        "ScriptAction",
        "HoverHandler",
        "PointHandler",
        "TapHandler",
        "WheelHandler",
        "Shortcut",
        "IdleInhibitor",
        "VideoFrameRelay",
    ] {
        item_visual_type(engine, name);
    }

    for name in ["Loader", "LazyLoader"] {
        mutate_type(engine, name, |meta| {
            item_common(meta);
            meta.default_property = Some("data".into());
        });
    }
    with_props(
        engine,
        "ParallelAnimation",
        &[
            ("paused", PropertyKind::Bool, QmlValue::Bool(false)),
            ("alwaysRunToEnd", PropertyKind::Bool, QmlValue::Bool(false)),
            ("property", PropertyKind::String, QmlValue::String(String::new())),
        ],
    );
    with_props(
        engine,
        "SequentialAnimation",
        &[
            ("paused", PropertyKind::Bool, QmlValue::Bool(false)),
            ("alwaysRunToEnd", PropertyKind::Bool, QmlValue::Bool(false)),
            ("property", PropertyKind::String, QmlValue::String(String::new())),
        ],
    );
    // Type specific/common properties used by Kabuto Shell.
    with_props(
        engine,
        "Rectangle",
        &[
            (
                "color",
                PropertyKind::Color,
                QmlValue::String("transparent".into()),
            ),
            ("radius", PropertyKind::Real, QmlValue::Number(0.0)),
            (
                "antialiasing",
                PropertyKind::Bool,
                QmlValue::Bool(false),
            ),
            ("gradient", PropertyKind::Var, QmlValue::Undefined),
        ],
    );
    with_props(
        engine,
        "Text",
        &[
            ("text", PropertyKind::String, QmlValue::String(String::new())),
            (
                "color",
                PropertyKind::Color,
                QmlValue::String("black".into()),
            ),
            ("font", PropertyKind::Var, QmlValue::Undefined),
            ("elide", PropertyKind::Int, QmlValue::Number(0.0)),
            (
                "horizontalAlignment",
                PropertyKind::Int,
                QmlValue::Number(0.0),
            ),
            (
                "verticalAlignment",
                PropertyKind::Int,
                QmlValue::Number(0.0),
            ),
            ("wrapMode", PropertyKind::Int, QmlValue::Number(0.0)),
            ("textFormat", PropertyKind::Int, QmlValue::Number(0.0)),
            (
                "maximumLineCount",
                PropertyKind::Int,
                QmlValue::Number(0.0),
            ),
            ("lineHeight", PropertyKind::Real, QmlValue::Number(1.0)),
            ("topPadding", PropertyKind::Real, QmlValue::Number(0.0)),
            (
                "bottomPadding",
                PropertyKind::Real,
                QmlValue::Number(0.0),
            ),
            ("leftPadding", PropertyKind::Real, QmlValue::Number(0.0)),
            (
                "rightPadding",
                PropertyKind::Real,
                QmlValue::Number(0.0),
            ),
            ("style", PropertyKind::Int, QmlValue::Number(0.0)),
            ("truncated", PropertyKind::Bool, QmlValue::Bool(false)),
        ],
    );
    with_props(
        engine,
        "TextInput",
        &[
            ("text", PropertyKind::String, QmlValue::String(String::new())),
            ("color", PropertyKind::Color, QmlValue::String("black".into())),
            ("font", PropertyKind::Var, QmlValue::Undefined),
            ("echoMode", PropertyKind::Int, QmlValue::Number(0.0)),
            (
                "horizontalAlignment",
                PropertyKind::Int,
                QmlValue::Number(0.0),
            ),
            (
                "verticalAlignment",
                PropertyKind::Int,
                QmlValue::Number(0.0),
            ),
            (
                "inputMethodHints",
                PropertyKind::Int,
                QmlValue::Number(0.0),
            ),
            (
                "activeFocusOnPress",
                PropertyKind::Bool,
                QmlValue::Bool(false),
            ),
            ("selectByMouse", PropertyKind::Bool, QmlValue::Bool(false)),
            (
                "passwordCharacter",
                PropertyKind::String,
                QmlValue::String(String::new()),
            ),
            (
                "selectedTextColor",
                PropertyKind::Color,
                QmlValue::String("white".into()),
            ),
            (
                "selectionColor",
                PropertyKind::Color,
                QmlValue::String("#308cc6".into()),
            ),
            ("validator", PropertyKind::Var, QmlValue::Undefined),
            ("cursorVisible", PropertyKind::Bool, QmlValue::Bool(false)),
        ],
    );
    for name in ["Image", "AnimatedImage"] {
        with_props(
            engine,
            name,
            &[
                ("source", PropertyKind::String, QmlValue::String(String::new())),
                ("fillMode", PropertyKind::Int, QmlValue::Number(0.0)),
                ("asynchronous", PropertyKind::Bool, QmlValue::Bool(false)),
                ("cache", PropertyKind::Bool, QmlValue::Bool(false)),
                ("smooth", PropertyKind::Bool, QmlValue::Bool(true)),
                ("mipmap", PropertyKind::Bool, QmlValue::Bool(false)),
                ("sourceSize", PropertyKind::Var, QmlValue::Undefined),
                ("status", PropertyKind::Int, QmlValue::Number(0.0)),
                ("progress", PropertyKind::Real, QmlValue::Number(0.0)),
                ("paintedWidth", PropertyKind::Real, QmlValue::Number(0.0)),
                ("paintedHeight", PropertyKind::Real, QmlValue::Number(0.0)),
                ("playing", PropertyKind::Bool, QmlValue::Bool(false)),
            ],
        );
    }
    with_props(
        engine,
        "AnimatedImage",
        &[("playing", PropertyKind::Bool, QmlValue::Bool(true))],
    );
    with_props(
        engine,
        "MouseArea",
        &[
            ("acceptedButtons", PropertyKind::Int, QmlValue::Number(1.0)),
            ("cursorShape", PropertyKind::Int, QmlValue::Number(0.0)),
            ("hoverEnabled", PropertyKind::Bool, QmlValue::Bool(false)),
            ("pressed", PropertyKind::Bool, QmlValue::Bool(false)),
            ("containsMouse", PropertyKind::Bool, QmlValue::Bool(false)),
            ("preventStealing", PropertyKind::Bool, QmlValue::Bool(false)),
        ],
    );
    with_props(
        engine,
        "Flickable",
        &[
            ("contentWidth", PropertyKind::Real, QmlValue::Number(0.0)),
            ("contentHeight", PropertyKind::Real, QmlValue::Number(0.0)),
            ("contentX", PropertyKind::Real, QmlValue::Number(0.0)),
            ("contentY", PropertyKind::Real, QmlValue::Number(0.0)),
            (
                "boundsBehavior",
                PropertyKind::Int,
                QmlValue::Number(0.0),
            ),
            (
                "flickableDirection",
                PropertyKind::Int,
                QmlValue::Number(0.0),
            ),
            ("interactive", PropertyKind::Bool, QmlValue::Bool(true)),
            ("flicking", PropertyKind::Bool, QmlValue::Bool(false)),
            ("moving", PropertyKind::Bool, QmlValue::Bool(false)),
        ],
    );
    with_props(
        engine,
        "ListView",
        &[
            ("model", PropertyKind::Var, QmlValue::Undefined),
            ("delegate", PropertyKind::Var, QmlValue::Undefined),
            ("currentIndex", PropertyKind::Int, QmlValue::Number(-1.0)),
            ("currentItem", PropertyKind::Var, QmlValue::Undefined),
            ("count", PropertyKind::Int, QmlValue::Number(0.0)),
            ("contentY", PropertyKind::Real, QmlValue::Number(0.0)),
            ("contentHeight", PropertyKind::Real, QmlValue::Number(0.0)),
            ("boundsBehavior", PropertyKind::Int, QmlValue::Number(0.0)),
            (
                "highlightMoveDuration",
                PropertyKind::Int,
                QmlValue::Number(0.0),
            ),
            (
                "highlightMoveVelocity",
                PropertyKind::Real,
                QmlValue::Number(0.0),
            ),
            (
                "highlightRangeMode",
                PropertyKind::Int,
                QmlValue::Number(0.0),
            ),
            ("keyNavigationWraps", PropertyKind::Bool, QmlValue::Bool(false)),
            ("preferredHighlightBegin", PropertyKind::Real, QmlValue::Number(0.0)),
            ("preferredHighlightEnd", PropertyKind::Real, QmlValue::Number(0.0)),
            ("snapMode", PropertyKind::Int, QmlValue::Number(0.0)),
            ("spacing", PropertyKind::Real, QmlValue::Number(0.0)),
            ("highlight", PropertyKind::Var, QmlValue::Undefined),
            ("header", PropertyKind::Var, QmlValue::Undefined),
            ("footer", PropertyKind::Var, QmlValue::Undefined),
        ],
    );
    with_props(
        engine,
        "GridView",
        &[
            ("model", PropertyKind::Var, QmlValue::Undefined),
            ("delegate", PropertyKind::Var, QmlValue::Undefined),
            ("cellWidth", PropertyKind::Real, QmlValue::Number(100.0)),
            ("cellHeight", PropertyKind::Real, QmlValue::Number(100.0)),
            ("boundsBehavior", PropertyKind::Int, QmlValue::Number(0.0)),
            ("keyNavigationWraps", PropertyKind::Bool, QmlValue::Bool(false)),
            ("reuseItems", PropertyKind::Bool, QmlValue::Bool(false)),
        ],
    );
    with_props(
        engine,
        "Column",
        &[
            ("spacing", PropertyKind::Real, QmlValue::Number(0.0)),
            ("padding", PropertyKind::Real, QmlValue::Number(0.0)),
            ("layoutDirection", PropertyKind::Int, QmlValue::Number(0.0)),
        ],
    );
    with_props(
        engine,
        "Row",
        &[
            ("spacing", PropertyKind::Real, QmlValue::Number(0.0)),
            ("padding", PropertyKind::Real, QmlValue::Number(0.0)),
            ("layoutDirection", PropertyKind::Int, QmlValue::Number(0.0)),
        ],
    );
    for name in ["GridLayout", "ColumnLayout", "RowLayout"] {
        with_props(
            engine,
            name,
            &[
                ("spacing", PropertyKind::Real, QmlValue::Number(0.0)),
                ("columnSpacing", PropertyKind::Real, QmlValue::Number(0.0)),
                ("rowSpacing", PropertyKind::Real, QmlValue::Number(0.0)),
                ("columns", PropertyKind::Int, QmlValue::Number(0.0)),
                ("rows", PropertyKind::Int, QmlValue::Number(0.0)),
                ("layoutDirection", PropertyKind::Int, QmlValue::Number(0.0)),
                ("uniformCellWidths", PropertyKind::Bool, QmlValue::Bool(false)),
                ("uniformCellHeights", PropertyKind::Bool, QmlValue::Bool(false)),
            ],
        );
    }
    with_props(
        engine,
        "Grid",
        &[
            ("spacing", PropertyKind::Real, QmlValue::Number(0.0)),
            ("columnSpacing", PropertyKind::Real, QmlValue::Number(0.0)),
            ("rowSpacing", PropertyKind::Real, QmlValue::Number(0.0)),
            ("columns", PropertyKind::Int, QmlValue::Number(4.0)),
            ("rows", PropertyKind::Int, QmlValue::Number(0.0)),
            ("flow", PropertyKind::Int, QmlValue::Number(0.0)),
            ("padding", PropertyKind::Real, QmlValue::Number(0.0)),
        ],
    );
    with_props(
        engine,
        "Flow",
        &[
            ("spacing", PropertyKind::Real, QmlValue::Number(0.0)),
            ("padding", PropertyKind::Real, QmlValue::Number(0.0)),
            ("layoutDirection", PropertyKind::Int, QmlValue::Number(0.0)),
            ("flow", PropertyKind::Int, QmlValue::Number(0.0)),
        ],
    );
    with_props(
        engine,
        "Canvas",
        &[
            ("antialiasing", PropertyKind::Bool, QmlValue::Bool(false)),
            ("renderStrategy", PropertyKind::Int, QmlValue::Number(0.0)),
            ("renderTarget", PropertyKind::Int, QmlValue::Number(0.0)),
            ("available", PropertyKind::Bool, QmlValue::Bool(false)),
            ("canvasSize", PropertyKind::Var, QmlValue::Undefined),
        ],
    );
    mutate_type(engine, "Canvas", |meta| {
        meta.methods.push(qml_runtime::MethodMeta {
            name: "requestPaint".into(),
            params: vec![],
            description: "Request a repaint".into(),
        });
    });
    with_props(
        engine,
        "ShaderEffect",
        &[
            ("fragmentShader", PropertyKind::String, QmlValue::String(String::new())),
            ("vertexShader", PropertyKind::String, QmlValue::String(String::new())),
            ("blending", PropertyKind::Bool, QmlValue::Bool(false)),
            ("source", PropertyKind::String, QmlValue::String(String::new())),
        ],
    );
    with_props(
        engine,
        "ShaderEffectSource",
        &[
            ("sourceItem", PropertyKind::Var, QmlValue::Undefined),
            ("hideSource", PropertyKind::Bool, QmlValue::Bool(false)),
            ("live", PropertyKind::Bool, QmlValue::Bool(true)),
            ("recursive", PropertyKind::Bool, QmlValue::Bool(false)),
            ("textureSize", PropertyKind::Var, QmlValue::Undefined),
            ("smooth", PropertyKind::Bool, QmlValue::Bool(true)),
        ],
    );
    with_props(
        engine,
        "MultiEffect",
        &[
            ("source", PropertyKind::Var, QmlValue::Undefined),
            ("blurEnabled", PropertyKind::Bool, QmlValue::Bool(false)),
            ("blur", PropertyKind::Real, QmlValue::Number(0.0)),
            ("blurMax", PropertyKind::Real, QmlValue::Number(32.0)),
            ("blurMultiplier", PropertyKind::Real, QmlValue::Number(0.0)),
            ("autoPaddingEnabled", PropertyKind::Bool, QmlValue::Bool(true)),
            ("shadowEnabled", PropertyKind::Bool, QmlValue::Bool(false)),
            ("shadowBlur", PropertyKind::Real, QmlValue::Number(1.0)),
            ("shadowColor", PropertyKind::Color, QmlValue::String("black".into())),
            ("shadowOpacity", PropertyKind::Real, QmlValue::Number(1.0)),
            ("shadowHorizontalOffset", PropertyKind::Real, QmlValue::Number(0.0)),
            ("shadowVerticalOffset", PropertyKind::Real, QmlValue::Number(0.0)),
            ("shadowScale", PropertyKind::Real, QmlValue::Number(1.0)),
            ("colorization", PropertyKind::Real, QmlValue::Number(0.0)),
            ("colorizationColor", PropertyKind::Color, QmlValue::String("transparent".into())),
            ("brightness", PropertyKind::Real, QmlValue::Number(0.0)),
            ("contrast", PropertyKind::Real, QmlValue::Number(0.0)),
            ("saturation", PropertyKind::Real, QmlValue::Number(0.0)),
            ("maskEnabled", PropertyKind::Bool, QmlValue::Bool(false)),
            ("maskSource", PropertyKind::Var, QmlValue::Undefined),
            ("paddingRect", PropertyKind::Var, QmlValue::Undefined),
        ],
    );
    with_props(
        engine,
        "Shape",
        &[
            ("antialiasing", PropertyKind::Bool, QmlValue::Bool(false)),
            ("smooth", PropertyKind::Bool, QmlValue::Bool(false)),
            ("preferredRendererType", PropertyKind::Int, QmlValue::Number(0.0)),
            ("data", PropertyKind::List, QmlValue::Array(Vec::new())),
        ],
    );
    with_props(
        engine,
        "ShapePath",
        &[
            ("startX", PropertyKind::Real, QmlValue::Number(0.0)),
            ("startY", PropertyKind::Real, QmlValue::Number(0.0)),
            ("fillColor", PropertyKind::Color, QmlValue::String("transparent".into())),
            ("fillGradient", PropertyKind::Var, QmlValue::Undefined),
            ("strokeColor", PropertyKind::Color, QmlValue::String("transparent".into())),
            ("strokeWidth", PropertyKind::Real, QmlValue::Number(0.0)),
            ("capStyle", PropertyKind::Int, QmlValue::Number(0.0)),
            ("joinStyle", PropertyKind::Int, QmlValue::Number(0.0)),
            ("pathElements", PropertyKind::List, QmlValue::Array(Vec::new())),
        ],
    );
    for name in [
        "PathArc",
        "PathLine",
        "PathPolyline",
        "PathSvg",
        "PathAngleArc",
        "PathMove",
        "PathCubic",
        "PathQuad",
    ] {
        with_props(
            engine,
            name,
            &[
                ("x", PropertyKind::Real, QmlValue::Number(0.0)),
                ("y", PropertyKind::Real, QmlValue::Number(0.0)),
                ("radiusX", PropertyKind::Real, QmlValue::Number(0.0)),
                ("radiusY", PropertyKind::Real, QmlValue::Number(0.0)),
                ("useLargeArc", PropertyKind::Bool, QmlValue::Bool(false)),
                ("direction", PropertyKind::Int, QmlValue::Number(0.0)),
                ("path", PropertyKind::String, QmlValue::String(String::new())),
                ("centerX", PropertyKind::Real, QmlValue::Number(0.0)),
                ("centerY", PropertyKind::Real, QmlValue::Number(0.0)),
                ("startAngle", PropertyKind::Real, QmlValue::Number(0.0)),
                ("sweepAngle", PropertyKind::Real, QmlValue::Number(0.0)),
                ("relativeX", PropertyKind::Real, QmlValue::Number(0.0)),
                ("relativeY", PropertyKind::Real, QmlValue::Number(0.0)),
                ("control1X", PropertyKind::Real, QmlValue::Number(0.0)),
                ("control1Y", PropertyKind::Real, QmlValue::Number(0.0)),
                ("control2X", PropertyKind::Real, QmlValue::Number(0.0)),
                ("control2Y", PropertyKind::Real, QmlValue::Number(0.0)),
            ],
        );
    }
    for name in ["ClippingRectangle", "IconImage"] {
        item_visual_type(engine, name);
    }
    with_props(
        engine,
        "ClippingRectangle",
        &[
            ("color", PropertyKind::Color, QmlValue::String("transparent".into())),
            ("radius", PropertyKind::Real, QmlValue::Number(0.0)),
            ("border", PropertyKind::Var, QmlValue::Undefined),
            ("sourceItem", PropertyKind::Var, QmlValue::Undefined),
        ],
    );
    with_props(
        engine,
        "IconImage",
        &[
            ("source", PropertyKind::String, QmlValue::String(String::new())),
            ("implicitSize", PropertyKind::Real, QmlValue::Number(0.0)),
            ("status", PropertyKind::Int, QmlValue::Number(0.0)),
            ("applyOnMask", PropertyKind::Bool, QmlValue::Bool(false)),
        ],
    );
    with_props(
        engine,
        "SystemClock",
        &[
            ("precision", PropertyKind::Int, QmlValue::Number(0.0)),
            ("date", PropertyKind::Var, QmlValue::Undefined),
            ("hours", PropertyKind::Int, QmlValue::Number(0.0)),
            ("minutes", PropertyKind::Int, QmlValue::Number(0.0)),
            ("seconds", PropertyKind::Int, QmlValue::Number(0.0)),
        ],
    );
    with_props(
        engine,
        "MediaPlayer",
        &[
            ("source", PropertyKind::String, QmlValue::String(String::new())),
            ("autoPlay", PropertyKind::Bool, QmlValue::Bool(false)),
            ("loops", PropertyKind::Int, QmlValue::Number(1.0)),
            ("videoOutput", PropertyKind::Var, QmlValue::Undefined),
            ("audioOutput", PropertyKind::Var, QmlValue::Undefined),
            ("playbackState", PropertyKind::Int, QmlValue::Number(0.0)),
            ("mediaStatus", PropertyKind::Int, QmlValue::Number(0.0)),
            ("error", PropertyKind::Int, QmlValue::Number(0.0)),
            ("errorString", PropertyKind::String, QmlValue::String(String::new())),
            ("hasVideo", PropertyKind::Bool, QmlValue::Bool(false)),
            ("hasAudio", PropertyKind::Bool, QmlValue::Bool(false)),
            ("duration", PropertyKind::Real, QmlValue::Number(0.0)),
            ("position", PropertyKind::Real, QmlValue::Number(0.0)),
            ("playing", PropertyKind::Bool, QmlValue::Bool(false)),
            ("volume", PropertyKind::Real, QmlValue::Number(1.0)),
            ("muted", PropertyKind::Bool, QmlValue::Bool(false)),
        ],
    );
    mutate_type(engine, "MediaPlayer", |meta| {
        for name in ["play", "pause", "stop", "setPosition"] {
            if !meta.methods.iter().any(|m| m.name == name) {
                meta.methods.push(qml_runtime::MethodMeta {
                    name: name.into(),
                    params: if name == "setPosition" {
                        vec!["position".into()]
                    } else {
                        vec![]
                    },
                    description: String::new(),
                });
            }
        }
    });
    with_props(
        engine,
        "VideoOutput",
        &[
            ("fillMode", PropertyKind::Int, QmlValue::Number(0.0)),
            ("videoSink", PropertyKind::Var, QmlValue::Undefined),
            ("sourceRect", PropertyKind::Var, QmlValue::Undefined),
        ],
    );
    with_props(
        engine,
        "VideoFrameRelay",
        &[
            ("source", PropertyKind::Var, QmlValue::Undefined),
            ("sink", PropertyKind::Var, QmlValue::Undefined),
            ("paused", PropertyKind::Bool, QmlValue::Bool(false)),
            ("maxFps", PropertyKind::Real, QmlValue::Number(30.0)),
            ("ready", PropertyKind::Bool, QmlValue::Bool(false)),
        ],
    );
    for name in ["Gradient", "LinearGradient", "RadialGradient"] {
        with_props(
            engine,
            name,
            &[
                ("orientation", PropertyKind::Int, QmlValue::Number(0.0)),
                ("x1", PropertyKind::Real, QmlValue::Number(0.0)),
                ("y1", PropertyKind::Real, QmlValue::Number(0.0)),
                ("x2", PropertyKind::Real, QmlValue::Number(0.0)),
                ("y2", PropertyKind::Real, QmlValue::Number(0.0)),
                ("centerX", PropertyKind::Real, QmlValue::Number(0.0)),
                ("centerY", PropertyKind::Real, QmlValue::Number(0.0)),
                ("centerRadius", PropertyKind::Real, QmlValue::Number(0.0)),
                ("focalX", PropertyKind::Real, QmlValue::Number(0.0)),
                ("focalY", PropertyKind::Real, QmlValue::Number(0.0)),
                ("focalRadius", PropertyKind::Real, QmlValue::Number(0.0)),
            ],
        );
    }
    with_props(
        engine,
        "GradientStop",
        &[
            ("position", PropertyKind::Real, QmlValue::Number(0.0)),
            ("color", PropertyKind::Color, QmlValue::String("black".into())),
        ],
    );
    with_props(
        engine,
        "TextMetrics",
        &[
            ("text", PropertyKind::String, QmlValue::String(String::new())),
            ("font", PropertyKind::Var, QmlValue::Undefined),
            ("width", PropertyKind::Real, QmlValue::Number(0.0)),
            ("height", PropertyKind::Real, QmlValue::Number(0.0)),
            ("advanceWidth", PropertyKind::Real, QmlValue::Number(0.0)),
            ("boundingRect", PropertyKind::Var, QmlValue::Undefined),
            ("elide", PropertyKind::Int, QmlValue::Number(0.0)),
            ("elideWidth", PropertyKind::Real, QmlValue::Number(0.0)),
            ("truncated", PropertyKind::Bool, QmlValue::Bool(false)),
            ("horizontalAlignment", PropertyKind::Int, QmlValue::Number(0.0)),
        ],
    );
    with_props(
        engine,
        "FontLoader",
        &[
            ("source", PropertyKind::String, QmlValue::String(String::new())),
            ("status", PropertyKind::Int, QmlValue::Number(0.0)),
            ("name", PropertyKind::String, QmlValue::String(String::new())),
        ],
    );
    with_props(
        engine,
        "FontMetrics",
        &[
            ("font", PropertyKind::Var, QmlValue::Undefined),
            ("height", PropertyKind::Real, QmlValue::Number(0.0)),
            ("ascent", PropertyKind::Real, QmlValue::Number(0.0)),
            ("descent", PropertyKind::Real, QmlValue::Number(0.0)),
            ("leading", PropertyKind::Real, QmlValue::Number(0.0)),
        ],
    );
    with_props(
        engine,
        "IntValidator",
        &[
            ("bottom", PropertyKind::Int, QmlValue::Number(i32::MIN as f64)),
            ("top", PropertyKind::Int, QmlValue::Number(i32::MAX as f64)),
        ],
    );
    with_props(
        engine,
        "Matrix4x4",
        &[("matrix", PropertyKind::Var, QmlValue::Undefined)],
    );
    for name in ["Translate", "Scale"] {
        with_props(
            engine,
            name,
            &[
                ("x", PropertyKind::Real, QmlValue::Number(0.0)),
                ("y", PropertyKind::Real, QmlValue::Number(0.0)),
                ("xScale", PropertyKind::Real, QmlValue::Number(1.0)),
                ("yScale", PropertyKind::Real, QmlValue::Number(1.0)),
                ("origin", PropertyKind::Var, QmlValue::Undefined),
            ],
        );
    }
    with_props(
        engine,
        "FrameAnimation",
        &[
            ("running", PropertyKind::Bool, QmlValue::Bool(false)),
            ("frameTime", PropertyKind::Real, QmlValue::Number(0.0)),
            ("smoothFrameTime", PropertyKind::Real, QmlValue::Number(0.0)),
            ("elapsedTime", PropertyKind::Real, QmlValue::Number(0.0)),
        ],
    );
    for name in ["PauseAnimation", "RotationAnimation"] {
        with_props(
            engine,
            name,
            &[
                ("duration", PropertyKind::Int, QmlValue::Number(250.0)),
                ("running", PropertyKind::Bool, QmlValue::Bool(false)),
                ("loops", PropertyKind::Int, QmlValue::Number(1.0)),
                ("from", PropertyKind::Var, QmlValue::Undefined),
                ("to", PropertyKind::Var, QmlValue::Undefined),
                ("property", PropertyKind::String, QmlValue::String(String::new())),
                ("target", PropertyKind::Var, QmlValue::Undefined),
                ("easing", PropertyKind::Var, QmlValue::Undefined),
            ],
        );
    }
    for name in ["OpacityAnimator", "RotationAnimator"] {
        with_props(
            engine,
            name,
            &[
                ("duration", PropertyKind::Int, QmlValue::Number(250.0)),
                ("running", PropertyKind::Bool, QmlValue::Bool(false)),
                ("target", PropertyKind::Var, QmlValue::Undefined),
                ("property", PropertyKind::String, QmlValue::String(String::new())),
                ("from", PropertyKind::Real, QmlValue::Number(0.0)),
                ("to", PropertyKind::Real, QmlValue::Number(0.0)),
                ("easing", PropertyKind::Var, QmlValue::Undefined),
            ],
        );
    }
    with_props(
        engine,
        "ScriptAction",
        &[("script", PropertyKind::Var, QmlValue::Undefined)],
    );
    for name in ["HoverHandler", "PointHandler", "TapHandler", "WheelHandler"] {
        with_props(
            engine,
            name,
            &[
                ("active", PropertyKind::Bool, QmlValue::Bool(false)),
                ("hovered", PropertyKind::Bool, QmlValue::Bool(false)),
                ("pressed", PropertyKind::Bool, QmlValue::Bool(false)),
                ("cursorShape", PropertyKind::Int, QmlValue::Number(0.0)),
                ("acceptedDevices", PropertyKind::Int, QmlValue::Number(0.0)),
                ("acceptedButtons", PropertyKind::Int, QmlValue::Number(1.0)),
                ("acceptedModifiers", PropertyKind::Int, QmlValue::Number(0.0)),
                ("blocking", PropertyKind::Bool, QmlValue::Bool(false)),
                ("point", PropertyKind::Var, QmlValue::Undefined),
                ("position", PropertyKind::Var, QmlValue::Undefined),
            ],
        );
    }
    with_props(
        engine,
        "Shortcut",
        &[
            ("sequence", PropertyKind::String, QmlValue::String(String::new())),
            ("enabled", PropertyKind::Bool, QmlValue::Bool(true)),
        ],
    );
    mutate_type(engine, "Shortcut", |meta| {
        if !meta.signals.iter().any(|s| s.name == "activated") {
            meta.signals.push(qml_runtime::SignalMeta {
                name: "activated".into(),
                params: vec![],
            });
        }
    });
    with_props(
        engine,
        "IdleInhibitor",
        &[
            ("window", PropertyKind::Var, QmlValue::Undefined),
            ("enabled", PropertyKind::Bool, QmlValue::Bool(false)),
            ("inhibiting", PropertyKind::Bool, QmlValue::Bool(false)),
        ],
    );
    with_props(
        engine,
        "Timer",
        &[
            ("repeat", PropertyKind::Bool, QmlValue::Bool(false)),
            ("running", PropertyKind::Bool, QmlValue::Bool(false)),
            ("paused", PropertyKind::Bool, QmlValue::Bool(false)),
        ],
    );
    // Grouped attached types and synthetic groups.
    for (name, props) in [
        (
            "Layout",
            vec![
                "fillWidth",
                "fillHeight",
                "preferredWidth",
                "preferredHeight",
                "minimumWidth",
                "minimumHeight",
                "maximumWidth",
                "maximumHeight",
                "alignment",
                "topMargin",
                "bottomMargin",
                "leftMargin",
                "rightMargin",
                "margins",
                "preferredSize",
                "minimumSize",
                "maximumSize",
                "row",
                "column",
            ],
        ),
        (
            "Accessible",
            vec![
                "name",
                "description",
                "role",
                "focusable",
                "checkable",
                "checked",
                "pressed",
            ],
        ),
        (
            "sourceSize",
            vec!["width", "height"],
        ),
        ("layer", vec!["enabled", "effect", "samples", "smooth", "textureSize"]),
        ("margins", vec!["top", "bottom", "left", "right"]),
        ("rect", vec!["x", "y", "width", "height"]),
        ("point", vec!["x", "y"]),
        ("size", vec!["width", "height"]),
        ("anchor", vec!["item", "edges", "gravity", "adjustment", "rect"]),
        (
            "WlrLayershell",
            vec![
                "layer",
                "namespace",
                "keyboardFocus",
                "exclusiveZone",
                "screen",
            ],
        ),
        ("BackgroundEffect", vec!["blurRegion", "enabled"]),
        ("section", vec!["delegate", "property", "criteria", "orientation"]),
    ] {
        new_type(engine, name, |meta| {
            for prop in props {
                add_prop(meta, prop, PropertyKind::Var, QmlValue::Undefined, false);
            }
        });
    }
    with_props(
        engine,
        "border",
        &[
            ("width", PropertyKind::Real, QmlValue::Number(0.0)),
            ("color", PropertyKind::Color, QmlValue::String("black".into())),
        ],
    );
    with_props(
        engine,
        "font",
        &[
            ("family", PropertyKind::String, QmlValue::String("sans-serif".into())),
            ("pixelSize", PropertyKind::Real, QmlValue::Number(16.0)),
            ("pointSize", PropertyKind::Real, QmlValue::Number(-1.0)),
            ("bold", PropertyKind::Bool, QmlValue::Bool(false)),
            ("italic", PropertyKind::Bool, QmlValue::Bool(false)),
            ("weight", PropertyKind::Var, QmlValue::Number(400.0)),
            ("capitalization", PropertyKind::Var, QmlValue::Number(0.0)),
            ("letterSpacing", PropertyKind::Real, QmlValue::Number(0.0)),
            ("wordSpacing", PropertyKind::Real, QmlValue::Number(0.0)),
            ("underline", PropertyKind::Bool, QmlValue::Bool(false)),
            ("strikeout", PropertyKind::Bool, QmlValue::Bool(false)),
            ("features", PropertyKind::List, QmlValue::Array(Vec::new())),
        ],
    );
    // Enum namespaces used directly from QML bindings.
    install_enum(
        engine,
        "Font",
        &[
            ("Thin", 100.0),
            ("ExtraLight", 200.0),
            ("Light", 300.0),
            ("Normal", 400.0),
            ("Medium", 500.0),
            ("DemiBold", 600.0),
            ("Bold", 700.0),
            ("ExtraBold", 800.0),
            ("Black", 900.0),
            ("PreferDefaultHinting", 0.0),
            ("PreferNoHinting", 1.0),
            ("PreferVerticalHinting", 2.0),
            ("PreferFullHinting", 3.0),
        ],
    );
    install_enum(
        engine,
        "Text",
        &[
            ("AlignLeft", 1.0),
            ("AlignRight", 2.0),
            ("AlignHCenter", 4.0),
            ("AlignJustify", 8.0),
            ("AlignTop", 32.0),
            ("AlignBottom", 64.0),
            ("AlignVCenter", 128.0),
            ("AlignBaseline", 256.0),
            ("ElideNone", 0.0),
            ("ElideRight", 1.0),
            ("ElideLeft", 2.0),
            ("ElideMiddle", 3.0),
            ("NoWrap", 0.0),
            ("WordWrap", 1.0),
            ("WrapAnywhere", 2.0),
            ("Wrap", 3.0),
            ("WrapAtWordBoundaryOrAnywhere", 4.0),
            ("PlainText", 0.0),
            ("StyledText", 1.0),
            ("AutoText", 2.0),
            ("RichText", 3.0),
            ("MarkdownText", 4.0),
            ("Ready", 1.0),
            ("Loading", 2.0),
            ("Error", 3.0),
        ],
    );
    install_enum(
        engine,
        "TextInput",
        &[
            ("Normal", 0.0),
            ("Password", 1.0),
            ("NoEcho", 2.0),
            ("PasswordEchoOnEdit", 3.0),
            ("AlignLeft", 1.0),
            ("AlignRight", 2.0),
            ("AlignHCenter", 4.0),
            ("AlignTop", 32.0),
            ("AlignBottom", 64.0),
            ("AlignVCenter", 128.0),
            ("ImhNone", 0.0),
            ("ImhNoPredictiveText", 1.0),
            ("ImhSensitiveData", 2.0),
            ("ImhUrlCharactersOnly", 4.0),
            ("ImhFormattedNumbersOnly", 8.0),
        ],
    );
    install_enum(
        engine,
        "Image",
        &[
            ("Null", 0.0),
            ("Ready", 1.0),
            ("Loading", 2.0),
            ("Error", 3.0),
            ("Stretch", 0.0),
            ("PreserveAspectFit", 1.0),
            ("PreserveAspectCrop", 2.0),
            ("Tile", 3.0),
            ("TileHorizontally", 4.0),
            ("TileVertically", 5.0),
            ("Pad", 6.0),
            ("MirrorVertically", 1.0),
        ],
    );
    install_enum(
        engine,
        "Flickable",
        &[
            ("StopAtBounds", 0.0),
            ("DragOverBounds", 1.0),
            ("OvershootBounds", 2.0),
            ("StopAtBoundsHorizontal", 4.0),
            ("StopAtBoundsVertical", 8.0),
            ("AutoFlickDirection", 0.0),
            ("HorizontalFlick", 1.0),
            ("VerticalFlick", 2.0),
            ("HorizontalAndVerticalFlick", 3.0),
        ],
    );
    install_enum(
        engine,
        "Shape",
        &[
            ("UnknownRenderer", 0.0),
            ("CurveRenderer", 1.0),
            ("GeometryRenderer", 2.0),
        ],
    );
    install_enum(
        engine,
        "ShapePath",
        &[
            ("FlatCap", 0.0),
            ("SquareCap", 1.0),
            ("RoundCap", 2.0),
            ("MiterJoin", 0.0),
            ("BevelJoin", 1.0),
            ("RoundJoin", 2.0),
        ],
    );
    install_enum(
        engine,
        "PathArc",
        &[("Clockwise", 0.0), ("Counterclockwise", 1.0)],
    );
    install_enum(
        engine,
        "SystemClock",
        &[
            ("Hours", 0.0),
            ("Minutes", 1.0),
            ("Seconds", 2.0),
            ("Milliseconds", 3.0),
        ],
    );
    install_enum(
        engine,
        "MediaPlayer",
        &[
            ("NoError", 0.0),
            ("ResourceError", 1.0),
            ("FormatError", 2.0),
            ("NetworkError", 3.0),
            ("AccessDenied", 4.0),
            ("ServiceMissing", 5.0),
            ("NoMedia", 0.0),
            ("LoadingMedia", 1.0),
            ("LoadedMedia", 2.0),
            ("StalledMedia", 3.0),
            ("BufferingMedia", 4.0),
            ("BufferedMedia", 5.0),
            ("EndOfMedia", 6.0),
            ("InvalidMedia", 7.0),
            ("StoppedState", 0.0),
            ("PlayingState", 1.0),
            ("PausedState", 2.0),
            ("Infinite", -1.0),
        ],
    );
    install_enum(
        engine,
        "VideoOutput",
        &[
            ("Stretch", 0.0),
            ("PreserveAspectFit", 1.0),
            ("PreserveAspectCrop", 2.0),
        ],
    );
    install_enum(
        engine,
        "Intersection",
        &[
            ("Combine", 0.0),
            ("Replace", 1.0),
            ("Subtract", 2.0),
            ("Intersect", 3.0),
            ("Include", 0.0),
            ("Exclude", 2.0),
        ],
    );
    install_enum(
        engine,
        "Edges",
        &[
            ("None", 0.0),
            ("Left", 1.0),
            ("Right", 2.0),
            ("Top", 4.0),
            ("Bottom", 8.0),
        ],
    );
    install_enum(
        engine,
        "PopupAdjustment",
        &[
            ("None", 0.0),
            ("SlideX", 1.0),
            ("SlideY", 2.0),
            ("FlipX", 4.0),
            ("FlipY", 8.0),
            ("ResizeX", 16.0),
            ("ResizeY", 32.0),
            ("All", 63.0),
        ],
    );
    install_enum(
        engine,
        "ExclusionMode",
        &[("Normal", 0.0), ("Ignore", 1.0)],
    );
    install_enum(
        engine,
        "Loader",
        &[
            ("Null", 0.0),
            ("Ready", 1.0),
            ("Loading", 2.0),
            ("Error", 3.0),
        ],
    );
    install_enum(
        engine,
        "Item",
        &[
            ("TopLeft", 0.0),
            ("Top", 1.0),
            ("TopRight", 2.0),
            ("Left", 3.0),
            ("Center", 4.0),
            ("Right", 5.0),
            ("BottomLeft", 6.0),
            ("Bottom", 7.0),
            ("BottomRight", 8.0),
        ],
    );
    install_enum(
        engine,
        "Animation",
        &[("Infinite", -1.0), ("Once", 1.0)],
    );
    install_enum(
        engine,
        "PointerDevice",
        &[
            ("Unknown", 0.0),
            ("Mouse", 1.0),
            ("TouchScreen", 2.0),
            ("TouchPad", 4.0),
            ("Stylus", 8.0),
            ("Pen", 16.0),
            ("Eraser", 32.0),
            ("AllDevices", 63.0),
        ],
    );
    install_enum(
        engine,
        "Grid",
        &[
            ("LeftToRight", 0.0),
            ("TopToBottom", 1.0),
            ("FlowLeftToRight", 0.0),
            ("FlowTopToBottom", 1.0),
        ],
    );
    install_enum(
        engine,
        "Gradient",
        &[("Vertical", 1.0), ("Horizontal", 2.0)],
    );
    install_enum(
        engine,
        "Window",
        &[
            ("Windowed", 0.0),
            ("Minimized", 1.0),
            ("Maximized", 2.0),
            ("FullScreen", 3.0),
        ],
    );
}


/// Register generic headless QtQuick item methods on the visual types.
pub fn register_qtquick_native_hooks(engine: &mut Engine) {
    let types = [
        "Item",
        "Rectangle",
        "Text",
        "TextInput",
        "Image",
        "AnimatedImage",
        "MouseArea",
        "Flickable",
        "FocusScope",
        "Column",
        "Row",
        "Grid",
        "Flow",
        "GridLayout",
        "ColumnLayout",
        "RowLayout",
        "ListView",
        "GridView",
        "Canvas",
        "Shape",
        "ShapePath",
        "ClippingRectangle",
        "IconImage",
        "VideoOutput",
        "PanelWindow",
        "FloatingWindow",
        "PopupWindow",
        "StyledSurface",
        "Loader",
        "Repeater",
        "Instantiator",
    ];
    for type_name in types {
        engine.register_native_factory(type_name, |engine, object| {
            engine.register_native_method(object, "mapToItem", |_engine, _object, _args| {
                let mut map = BTreeMap::new();
                map.insert("x".into(), QmlValue::Number(0.0));
                map.insert("y".into(), QmlValue::Number(0.0));
                Ok(QmlValue::Map(map))
            });
            engine.register_native_method(object, "mapFromItem", |_engine, _object, _args| {
                let mut map = BTreeMap::new();
                map.insert("x".into(), QmlValue::Number(0.0));
                map.insert("y".into(), QmlValue::Number(0.0));
                Ok(QmlValue::Map(map))
            });
            engine.register_native_method(object, "forceActiveFocus", |engine, object, _args| {
                let _ = engine.set_property(object, "focus", QmlValue::Bool(true));
                let _ = engine.set_property(object, "activeFocus", QmlValue::Bool(true));
                Ok(QmlValue::Undefined)
            });
            engine.register_native_method(object, "contains", |_engine, _object, _args| {
                Ok(QmlValue::Bool(false))
            });
            engine.register_native_method(object, "childAt", |_engine, _object, _args| {
                Ok(QmlValue::Null)
            });
            engine.register_native_method(object, "grabToImage", |_engine, _object, _args| {
                Ok(QmlValue::Undefined)
            });
            engine.register_native_method(object, "requestPaint", |_engine, _object, _args| {
                Ok(QmlValue::Undefined)
            });
        });
    }
    engine.register_native_factory("SystemClock", |engine, object| {
        let mut date = BTreeMap::new();
        date.insert(
            "__date_ms".into(),
            QmlValue::Number(engine.clock_ms()),
        );
        let _ = engine.set_property(object, "date", QmlValue::Map(date));
    });
}
