//! Registration of every QML type/enum namespace needed by Kabuto Shell.
//!
//! Types registered here are metadata-only unless a module installs native
//! factories/methods on top of them. Existing metadata from `kani-shell` and
//! `qml-runtime` is extended in place so builtin behaviors (Repeater,
//! Layout, Timer, ...) are preserved.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use qml_runtime::{Engine, ObjectId, QmlValue, TypeMetadata};
use qml_syntax::PropertyKind;

use crate::state::{LoadedFont, SharedState};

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
        ("focusScope", PropertyKind::Bool, QmlValue::Bool(false)),
        ("activeFocusItem", PropertyKind::Var, QmlValue::Null),
        ("states", PropertyKind::List, QmlValue::Array(Vec::new())),
        ("state", PropertyKind::String, QmlValue::String(String::new())),
        ("transitions", PropertyKind::List, QmlValue::Array(Vec::new())),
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
    for (method, params) in [
        ("forceActiveFocus", vec![]),
        ("nextItemInFocusChain", vec![]),
        ("contains", vec!["x", "y"]),
        ("mapToItem", vec!["item", "x", "y"]),
        ("mapFromItem", vec!["item", "x", "y"]),
        ("childAt", vec!["x", "y"]),
        ("grabToImage", vec![]),
    ] {
        if !meta.methods.iter().any(|m| m.name == method) {
            meta.methods.push(qml_runtime::MethodMeta {
                name: method.into(),
                params: params.into_iter().map(str::to_string).collect(),
                description: String::new(),
            });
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
    for name in ["Window", "PanelWindow", "FloatingWindow", "PopupWindow"] {
        item_visual_type(engine, name);
    }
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
    // Extended multimedia properties, signals and methods.
    with_props(
        engine,
        "Video",
        &[
            ("source", PropertyKind::String, QmlValue::String(String::new())),
            ("fillMode", PropertyKind::Int, QmlValue::Number(0.0)),
            ("loops", PropertyKind::Int, QmlValue::Number(1.0)),
            ("muted", PropertyKind::Bool, QmlValue::Bool(false)),
            ("autoPlay", PropertyKind::Bool, QmlValue::Bool(false)),
            ("playing", PropertyKind::Bool, QmlValue::Bool(false)),
            ("volume", PropertyKind::Real, QmlValue::Number(1.0)),
            ("paused", PropertyKind::Bool, QmlValue::Bool(false)),
            ("position", PropertyKind::Real, QmlValue::Number(0.0)),
            ("duration", PropertyKind::Real, QmlValue::Number(0.0)),
            ("playbackState", PropertyKind::Int, QmlValue::Number(0.0)),
            ("mediaStatus", PropertyKind::Int, QmlValue::Number(0.0)),
            ("status", PropertyKind::Int, QmlValue::Number(0.0)),
            ("error", PropertyKind::Int, QmlValue::Number(0.0)),
            ("errorString", PropertyKind::String, QmlValue::String(String::new())),
            ("hasVideo", PropertyKind::Bool, QmlValue::Bool(false)),
            ("hasAudio", PropertyKind::Bool, QmlValue::Bool(false)),
            ("playbackRate", PropertyKind::Real, QmlValue::Number(1.0)),
            ("loopCount", PropertyKind::Int, QmlValue::Number(0.0)),
        ],
    );
    with_props(
        engine,
        "AnimatedImage",
        &[
            ("paused", PropertyKind::Bool, QmlValue::Bool(false)),
            ("status", PropertyKind::Int, QmlValue::Number(0.0)),
            ("source", PropertyKind::String, QmlValue::String(String::new())),
            ("playing", PropertyKind::Bool, QmlValue::Bool(true)),
            ("loops", PropertyKind::Int, QmlValue::Number(1.0)),
            ("speed", PropertyKind::Real, QmlValue::Number(1.0)),
            ("currentFrame", PropertyKind::Int, QmlValue::Number(0.0)),
            ("frameCount", PropertyKind::Int, QmlValue::Number(0.0)),
        ],
    );
    with_props(
        engine,
        "MediaPlayer",
        &[
            ("playbackRate", PropertyKind::Real, QmlValue::Number(1.0)),
            ("loopCount", PropertyKind::Int, QmlValue::Number(0.0)),
            ("status", PropertyKind::Int, QmlValue::Number(0.0)),
            ("paused", PropertyKind::Bool, QmlValue::Bool(false)),
        ],
    );
    with_props(
        engine,
        "VideoOutput",
        &[
            ("source", PropertyKind::Var, QmlValue::Undefined),
            ("orientation", PropertyKind::Int, QmlValue::Number(0.0)),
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
    for type_name in ["MediaPlayer", "Video"] {
        mutate_type(engine, type_name, |meta| {
            for (signal, params) in [
                ("positionChanged", vec![]),
                ("durationChanged", vec![]),
                ("mediaStatusChanged", vec![]),
                ("playbackStateChanged", vec![]),
                ("errorOccurred", vec!["error", "errorString"]),
                ("errorChanged", vec![]),
                ("sourceChanged", vec![]),
                ("playingChanged", vec![]),
                ("pausedChanged", vec![]),
                ("hasVideoChanged", vec![]),
                ("hasAudioChanged", vec![]),
                ("loopsChanged", vec![]),
                ("loopCountChanged", vec![]),
                ("volumeChanged", vec![]),
                ("mutedChanged", vec![]),
                ("playbackRateChanged", vec![]),
                ("statusChanged", vec![]),
                ("frameChanged", vec![]),
            ] {
                if !meta.signals.iter().any(|s| s.name == signal) {
                    meta.signals.push(qml_runtime::SignalMeta {
                        name: signal.into(),
                        params: params.into_iter().map(str::to_string).collect(),
                    });
                }
            }
            for (method, params) in [
                ("play", vec![]),
                ("pause", vec![]),
                ("stop", vec![]),
                ("setPosition", vec!["position"]),
                ("seek", vec!["offset"]),
                ("togglePlayback", vec![]),
            ] {
                if !meta.methods.iter().any(|m| m.name == method) {
                    meta.methods.push(qml_runtime::MethodMeta {
                        name: method.into(),
                        params: params.into_iter().map(str::to_string).collect(),
                        description: String::new(),
                    });
                }
            }
        });
    }
    mutate_type(engine, "AnimatedImage", |meta| {
        for (signal, params) in [
            ("currentFrameChanged", vec![]),
            ("frameCountChanged", vec![]),
            ("playingChanged", vec![]),
            ("pausedChanged", vec![]),
            ("loopsChanged", vec![]),
            ("statusChanged", vec![]),
            ("frameChanged", vec![]),
            ("loopCountChanged", vec![]),
        ] {
            if !meta.signals.iter().any(|s| s.name == signal) {
                meta.signals.push(qml_runtime::SignalMeta {
                    name: signal.into(),
                    params: params.into_iter().map(str::to_string).collect(),
                });
            }
        }
    });
    mutate_type(engine, "VideoOutput", |meta| {
        for (signal, params) in [("frameChanged", vec![]), ("sourceChanged", vec![])] {
            if !meta.signals.iter().any(|s| s.name == signal) {
                meta.signals.push(qml_runtime::SignalMeta {
                    name: signal.into(),
                    params: params.into_iter().map(str::to_string).collect(),
                });
            }
        }
    });
    mutate_type(engine, "VideoFrameRelay", |meta| {
        for (signal, params) in [
            ("readyChanged", vec![]),
            ("frameChanged", vec![]),
            ("sourceChanged", vec![]),
        ] {
            if !meta.signals.iter().any(|s| s.name == signal) {
                meta.signals.push(qml_runtime::SignalMeta {
                    name: signal.into(),
                    params: params.into_iter().map(str::to_string).collect(),
                });
            }
        }
    });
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
    mutate_type(engine, "TextMetrics", |meta| {
        let zero_rect = QmlValue::Map(
            [
                ("x", QmlValue::Number(0.0)),
                ("y", QmlValue::Number(0.0)),
                ("width", QmlValue::Number(0.0)),
                ("height", QmlValue::Number(0.0)),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_string(), v))
            .collect(),
        );
        for (name, kind, default, readonly) in [
            ("text", PropertyKind::String, QmlValue::String(String::new()), false),
            ("font", PropertyKind::Var, default_font_map(), false),
            ("textFormat", PropertyKind::Int, QmlValue::Number(0.0), false),
            ("width", PropertyKind::Real, QmlValue::Number(0.0), true),
            ("height", PropertyKind::Real, QmlValue::Number(0.0), true),
            ("advanceWidth", PropertyKind::Real, QmlValue::Number(0.0), true),
            ("advanceHeight", PropertyKind::Real, QmlValue::Number(0.0), true),
            ("boundingRect", PropertyKind::Var, zero_rect.clone(), true),
            ("tightBoundingRect", PropertyKind::Var, zero_rect, true),
            ("elide", PropertyKind::Int, QmlValue::Number(0.0), false),
            ("elideWidth", PropertyKind::Real, QmlValue::Number(0.0), false),
            ("elidedText", PropertyKind::String, QmlValue::String(String::new()), true),
            ("truncated", PropertyKind::Bool, QmlValue::Bool(false), true),
            ("horizontalAlignment", PropertyKind::Int, QmlValue::Number(0.0), false),
        ] {
            add_prop(meta, name, kind, default, readonly);
        }
    });
    mutate_type(engine, "FontLoader", |meta| {
        for (name, kind, default, readonly) in [
            ("source", PropertyKind::String, QmlValue::String(String::new()), false),
            ("status", PropertyKind::Int, QmlValue::Number(0.0), true),
            ("name", PropertyKind::String, QmlValue::String(String::new()), true),
        ] {
            add_prop(meta, name, kind, default, readonly);
        }
    });
    mutate_type(engine, "FontMetrics", |meta| {
        for (name, kind, default, readonly) in [
            ("font", PropertyKind::Var, default_font_map(), false),
            ("height", PropertyKind::Real, QmlValue::Number(0.0), true),
            ("ascent", PropertyKind::Real, QmlValue::Number(0.0), true),
            ("descent", PropertyKind::Real, QmlValue::Number(0.0), true),
            ("leading", PropertyKind::Real, QmlValue::Number(0.0), true),
            ("averageCharacterWidth", PropertyKind::Real, QmlValue::Number(0.0), true),
            ("lineSpacing", PropertyKind::Real, QmlValue::Number(0.0), true),
            ("underlinePosition", PropertyKind::Real, QmlValue::Number(0.0), true),
            ("overlinePosition", PropertyKind::Real, QmlValue::Number(0.0), true),
            ("strikeOutPosition", PropertyKind::Real, QmlValue::Number(0.0), true),
            ("lineWidth", PropertyKind::Real, QmlValue::Number(0.0), true),
        ] {
            add_prop(meta, name, kind, default, readonly);
        }
        for method in [
            "advanceWidth",
            "horizontalAdvance",
            "boundingRect",
            "tightBoundingRect",
            "elidedText",
        ] {
            if !meta.methods.iter().any(|m| m.name == method) {
                meta.methods.push(qml_runtime::MethodMeta {
                    name: method.into(),
                    params: vec![],
                    description: String::new(),
                });
            }
        }
    });
    mutate_type(engine, "IntValidator", |meta| {
        for (name, kind, default, readonly) in [
            ("bottom", PropertyKind::Int, QmlValue::Number(i32::MIN as f64), false),
            ("top", PropertyKind::Int, QmlValue::Number(i32::MAX as f64), false),
            ("locale", PropertyKind::Var, QmlValue::Undefined, false),
        ] {
            add_prop(meta, name, kind, default, readonly);
        }
        for method in ["validate", "hasPartial"] {
            if !meta.methods.iter().any(|m| m.name == method) {
                meta.methods.push(qml_runtime::MethodMeta {
                    name: method.into(),
                    params: if method == "validate" || method == "hasPartial" {
                        vec!["input".into()]
                    } else {
                        vec![]
                    },
                    description: String::new(),
                });
            }
        }
    });
    mutate_type(engine, "TextInput", |meta| {
        for (name, kind, default, readonly) in [
            ("displayText", PropertyKind::String, QmlValue::String(String::new()), true),
            ("cursorPosition", PropertyKind::Int, QmlValue::Number(0.0), false),
            ("selectionStart", PropertyKind::Int, QmlValue::Number(0.0), false),
            ("selectionEnd", PropertyKind::Int, QmlValue::Number(0.0), false),
            ("selectedText", PropertyKind::String, QmlValue::String(String::new()), true),
            ("readOnly", PropertyKind::Bool, QmlValue::Bool(false), false),
            ("maxLength", PropertyKind::Int, QmlValue::Number(32767.0), false),
            ("inputMask", PropertyKind::String, QmlValue::String(String::new()), false),
            ("acceptableInput", PropertyKind::Bool, QmlValue::Bool(true), true),
        ] {
            add_prop(meta, name, kind, default, readonly);
        }
        for (method, params) in [
            ("select", vec!["start", "end"]),
            ("selectAll", vec![]),
            ("deselect", vec![]),
            ("copy", vec![]),
            ("cut", vec![]),
            ("paste", vec![]),
            ("insert", vec!["position", "text"]),
            ("remove", vec!["start", "end"]),
            ("positionToRectangle", vec!["position"]),
        ] {
            if !meta.methods.iter().any(|m| m.name == method) {
                meta.methods.push(qml_runtime::MethodMeta {
                    name: method.into(),
                    params: params.into_iter().map(str::to_string).collect(),
                    description: String::new(),
                });
            }
        }
        for signal in ["textEdited", "editingFinished", "accepted", "textChanged"] {
            if !meta.signals.iter().any(|s| s.name == signal) {
                meta.signals.push(qml_runtime::SignalMeta {
                    name: signal.into(),
                    params: if signal == "textEdited" { vec!["text".into()] } else { vec![] },
                });
            }
        }
    });
    // QtQuick states, transitions and attached Keys types.
    for (name, props) in [
        (
            "State",
            vec![
                ("name", PropertyKind::String, QmlValue::String(String::new())),
                ("when", PropertyKind::Bool, QmlValue::Bool(false)),
                ("extend", PropertyKind::String, QmlValue::String(String::new())),
            ],
        ),
        (
            "PropertyChanges",
            vec![
                ("target", PropertyKind::Var, QmlValue::Undefined),
                ("name", PropertyKind::String, QmlValue::String(String::new())),
                ("value", PropertyKind::Var, QmlValue::Undefined),
                ("restoreEntry", PropertyKind::Bool, QmlValue::Bool(true)),
                ("restoreEntryValues", PropertyKind::Bool, QmlValue::Bool(true)),
                ("explicit", PropertyKind::Bool, QmlValue::Bool(false)),
            ],
        ),
        (
            "Transition",
            vec![
                ("from", PropertyKind::String, QmlValue::String("*".into())),
                ("to", PropertyKind::String, QmlValue::String("*".into())),
                ("running", PropertyKind::Bool, QmlValue::Bool(false)),
                ("enabled", PropertyKind::Bool, QmlValue::Bool(true)),
                ("animations", PropertyKind::List, QmlValue::Array(Vec::new())),
            ],
        ),
        (
            "Keys",
            vec![
                ("enabled", PropertyKind::Bool, QmlValue::Bool(true)),
                ("forwardTo", PropertyKind::Var, QmlValue::Undefined),
                ("priority", PropertyKind::Int, QmlValue::Number(1.0)),
                ("BeforeItem", PropertyKind::Int, QmlValue::Number(1.0)),
                ("AfterItem", PropertyKind::Int, QmlValue::Number(2.0)),
            ],
        ),
        (
            "ItemGrabResult",
            vec![
                ("url", PropertyKind::String, QmlValue::String(String::new())),
                ("image", PropertyKind::Var, QmlValue::Undefined),
                ("ready", PropertyKind::Bool, QmlValue::Bool(true)),
                ("width", PropertyKind::Real, QmlValue::Number(0.0)),
                ("height", PropertyKind::Real, QmlValue::Number(0.0)),
            ],
        ),
        (
            "KeyEvent",
            vec![
                ("key", PropertyKind::Int, QmlValue::Number(0.0)),
                ("text", PropertyKind::String, QmlValue::String(String::new())),
                ("modifiers", PropertyKind::Int, QmlValue::Number(0.0)),
                ("accepted", PropertyKind::Bool, QmlValue::Bool(false)),
                ("isAutoRepeat", PropertyKind::Bool, QmlValue::Bool(false)),
            ],
        ),
    ] {
        mutate_type(engine, name, |meta| {
            for (prop, kind, default) in props {
                if meta.property(prop).is_none() {
                    add_prop(meta, prop, kind, default.clone(), false);
                }
            }
        });
    }
    mutate_type(engine, "ItemGrabResult", |meta| {
        if !meta.signals.iter().any(|s| s.name == "ready") {
            meta.signals.push(qml_runtime::SignalMeta { name: "ready".into(), params: vec![] });
        }
        if !meta.methods.iter().any(|m| m.name == "saveToFile") {
            meta.methods.push(qml_runtime::MethodMeta {
                name: "saveToFile".into(),
                params: vec!["filename".into()],
                description: String::new(),
            });
        }
    });
    mutate_type(engine, "Transition", |meta| {
        for signal in ["finished", "runningChanged"] {
            if !meta.signals.iter().any(|s| s.name == signal) {
                meta.signals.push(qml_runtime::SignalMeta { name: signal.into(), params: vec![] });
            }
        }
    });
    for name in ["PropertyAnimation", "NumberAnimation", "ColorAnimation", "RotationAnimation", "OpacityAnimator", "RotationAnimator", "ScaleAnimator"] {
        with_props(engine, name, &[("properties", PropertyKind::String, QmlValue::String(String::new()))]);
    }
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
        "FontLoader",
        &[
            ("Null", 0.0),
            ("Loading", 1.0),
            ("Ready", 2.0),
            ("Error", 3.0),
        ],
    );
    install_enum(
        engine,
        "IntValidator",
        &[
            ("Acceptable", 0.0),
            ("Intermediate", 1.0),
            ("Invalid", 2.0),
        ],
    );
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
    install_enum(
        engine,
        "Keys",
        &[("BeforeItem", 1.0), ("AfterItem", 2.0)],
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
            engine.register_native_method(object, "mapToItem", |engine, object, args| {
                let target = args.first().and_then(QmlValue::as_object);
                let x = args.get(1).and_then(QmlValue::as_f64).unwrap_or(0.0);
                let y = args.get(2).and_then(QmlValue::as_f64).unwrap_or(0.0);
                let (mx, my) = engine.map_point_to_item(object, target, x, y);
                let mut map = BTreeMap::new();
                map.insert("x".into(), QmlValue::Number(mx));
                map.insert("y".into(), QmlValue::Number(my));
                Ok(QmlValue::Map(map))
            });
            engine.register_native_method(object, "mapFromItem", |engine, object, args| {
                let source = args.first().and_then(QmlValue::as_object);
                let x = args.get(1).and_then(QmlValue::as_f64).unwrap_or(0.0);
                let y = args.get(2).and_then(QmlValue::as_f64).unwrap_or(0.0);
                let (mx, my) = engine.map_point_from_item(object, source, x, y);
                let mut map = BTreeMap::new();
                map.insert("x".into(), QmlValue::Number(mx));
                map.insert("y".into(), QmlValue::Number(my));
                Ok(QmlValue::Map(map))
            });
            engine.register_native_method(object, "forceActiveFocus", |engine, object, args| {
                engine.force_active_focus(object, args.first().cloned());
                Ok(QmlValue::Undefined)
            });
            engine.register_native_method(object, "contains", |engine, object, args| {
                let x = args.first().and_then(QmlValue::as_f64).unwrap_or(0.0);
                let y = args.get(1).and_then(QmlValue::as_f64).unwrap_or(0.0);
                Ok(QmlValue::Bool(engine.item_contains_point(object, x, y)))
            });
            engine.register_native_method(object, "childAt", |engine, object, args| {
                let x = args.first().and_then(QmlValue::as_f64).unwrap_or(0.0);
                let y = args.get(1).and_then(QmlValue::as_f64).unwrap_or(0.0);
                Ok(engine
                    .item_child_at(object, x, y)
                    .map(QmlValue::Object)
                    .unwrap_or(QmlValue::Null))
            });
            engine.register_native_method(object, "grabToImage", |engine, object, _args| {
                Ok(QmlValue::Object(engine.grab_item_to_image(object)))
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


const FONT_LOADER_NULL: f64 = 0.0;
const FONT_LOADER_READY: f64 = 2.0;
const FONT_LOADER_ERROR: f64 = 3.0;

fn default_font_map() -> QmlValue {
    let mut map = BTreeMap::new();
    map.insert("family".into(), QmlValue::String("sans-serif".into()));
    map.insert("pixelSize".into(), QmlValue::Number(16.0));
    map.insert("pointSize".into(), QmlValue::Number(-1.0));
    map.insert("weight".into(), QmlValue::Number(400.0));
    map.insert("bold".into(), QmlValue::Bool(false));
    map.insert("italic".into(), QmlValue::Bool(false));
    map.insert("letterSpacing".into(), QmlValue::Number(0.0));
    map.insert("wordSpacing".into(), QmlValue::Number(0.0));
    map.insert("capitalization".into(), QmlValue::Number(0.0));
    QmlValue::Map(map)
}

fn metric_number(value: Option<&QmlValue>) -> Option<f64> {
    match value? {
        QmlValue::Number(number) if number.is_finite() => Some(*number),
        QmlValue::Bool(flag) => Some(if *flag { 1.0 } else { 0.0 }),
        QmlValue::String(text) => text.trim().parse::<f64>().ok().filter(|v| v.is_finite()),
        _ => None,
    }
}

fn metric_bool(value: Option<&QmlValue>) -> bool {
    match value {
        Some(QmlValue::Bool(flag)) => *flag,
        Some(QmlValue::Number(number)) => *number != 0.0,
        Some(QmlValue::String(text)) => text == "true" || text == "1",
        _ => false,
    }
}

fn metric_string(value: Option<&QmlValue>) -> String {
    value
        .map(QmlValue::to_js_string)
        .unwrap_or_default()
}

#[derive(Debug, Clone)]
struct FontSpec {
    family: String,
    pixel_size: f64,
    weight: f64,
    italic: bool,
    letter_spacing: f64,
    word_spacing: f64,
    mono: bool,
}

impl Default for FontSpec {
    fn default() -> Self {
        Self::from_parts(
            String::new(),
            Some(16.0),
            Some(-1.0),
            Some(400.0),
            false,
            false,
            Some(0.0),
            Some(0.0),
        )
    }
}

impl FontSpec {
    #[allow(clippy::too_many_arguments)]
    fn from_parts(
        family: String,
        pixel_size: Option<f64>,
        point_size: Option<f64>,
        weight: Option<f64>,
        bold: bool,
        italic: bool,
        letter_spacing: Option<f64>,
        word_spacing: Option<f64>,
    ) -> Self {
        let pixel_size = pixel_size
            .filter(|size| *size > 0.0)
            .or_else(|| {
                point_size
                    .filter(|size| *size > 0.0)
                    .map(|size| size * 4.0 / 3.0)
            })
            .unwrap_or(16.0);
        let weight = weight
            .filter(|weight| (100.0..=900.0).contains(weight))
            .unwrap_or(if bold { 700.0 } else { 400.0 });
        let lower = family.to_ascii_lowercase();
        let mono = lower.contains("mono")
            || lower.contains("code")
            || lower.contains("consol")
            || lower.contains("courier")
            || lower.contains("fixed");
        Self {
            family: family.trim().to_string(),
            pixel_size,
            weight,
            italic,
            letter_spacing: letter_spacing.unwrap_or(0.0),
            word_spacing: word_spacing.unwrap_or(0.0),
            mono,
        }
    }

    fn from_args(args: &[QmlValue], start: usize) -> Self {
        let family = metric_string(args.get(start));
        let pixel_size = metric_number(args.get(start + 1));
        let point_size = metric_number(args.get(start + 2));
        let weight = metric_number(args.get(start + 3));
        let bold = metric_bool(args.get(start + 4));
        let italic = metric_bool(args.get(start + 5));
        let letter_spacing = metric_number(args.get(start + 6));
        let word_spacing = metric_number(args.get(start + 7));
        Self::from_parts(
            family,
            pixel_size,
            point_size,
            weight,
            bold,
            italic,
            letter_spacing,
            word_spacing,
        )
    }

    fn from_object(engine: &Engine, id: ObjectId) -> Self {
        let get = |name: &str| engine.get_property(id, name).ok();
        let family = get("family").map(|v| v.to_js_string()).unwrap_or_default();
        let pixel_size = metric_number(get("pixelSize").as_ref());
        let point_size = metric_number(get("pointSize").as_ref());
        let bold_value = get("bold");
        let bold = metric_bool(bold_value.as_ref());
        let weight = metric_number(get("weight").as_ref());
        let italic_value = get("italic");
        let italic = metric_bool(italic_value.as_ref());
        let letter_spacing = metric_number(get("letterSpacing").as_ref());
        let word_spacing = metric_number(get("wordSpacing").as_ref());
        Self::from_parts(
            family,
            pixel_size,
            point_size,
            weight,
            bold,
            italic,
            letter_spacing,
            word_spacing,
        )
    }

    fn from_map(map: &BTreeMap<String, QmlValue>) -> Self {
        let family = map
            .get("family")
            .map(QmlValue::to_js_string)
            .unwrap_or_default();
        let pixel_size = metric_number(map.get("pixelSize"));
        let point_size = metric_number(map.get("pointSize"));
        let bold = metric_bool(map.get("bold"));
        let weight = metric_number(map.get("weight"));
        let italic = metric_bool(map.get("italic"));
        let letter_spacing = metric_number(map.get("letterSpacing"));
        let word_spacing = metric_number(map.get("wordSpacing"));
        Self::from_parts(
            family,
            pixel_size,
            point_size,
            weight,
            bold,
            italic,
            letter_spacing,
            word_spacing,
        )
    }
}

fn font_from_property(engine: &Engine, object: ObjectId, property: &str) -> FontSpec {
    match engine.get_property(object, property).ok() {
        Some(QmlValue::Object(id)) => FontSpec::from_object(engine, id),
        Some(QmlValue::Map(map)) => FontSpec::from_map(&map),
        _ => FontSpec::default(),
    }
}

fn font_fields_expr() -> &'static str {
    r#"font, (font ? font.family : ""), (font ? font.pixelSize : 16), (font ? font.pointSize : -1), (font ? font.weight : 400), (font ? font.bold : false), (font ? font.italic : false), (font ? font.letterSpacing : 0), (font ? font.wordSpacing : 0)"#
}

fn glyph_advance(ch: char, font: &FontSpec) -> f64 {
    let em = font.pixel_size.max(1.0);
    let factor = if font.mono {
        0.6
    } else if ch == ' ' {
        0.30
    } else if ch == '\t' {
        1.20
    } else if ch.is_ascii_digit() {
        0.56
    } else if matches!(
        ch,
        'i' | 'l' | 'I' | '!' | '.' | ',' | ':' | ';' | '\'' | '|' | '`'
    ) {
        0.28
    } else if matches!(ch, 'm' | 'w' | 'M' | 'W' | '@' | '#' | '%' | '&') {
        0.85
    } else if ch.is_ascii_uppercase() {
        0.64
    } else if ch.is_ascii_lowercase() {
        0.50
    } else if ch.is_ascii_punctuation() {
        0.35
    } else if (ch as u32) > 0x2E80 {
        1.0
    } else {
        0.55
    };
    let weight = if font.weight >= 600.0 { 1.04 } else { 1.0 };
    let slant = if font.italic { 1.01 } else { 1.0 };
    let mut advance = em * factor * weight * slant + font.letter_spacing;
    if ch == ' ' {
        advance += font.word_spacing;
    }
    advance.max(0.0)
}

fn text_line_width(line: &str, font: &FontSpec) -> f64 {
    line.chars().map(|ch| glyph_advance(ch, font)).sum()
}

fn advance_width(text: &str, font: &FontSpec) -> f64 {
    if text.is_empty() {
        return 0.0;
    }
    text.split('\n')
        .map(|line| text_line_width(line.trim_end_matches('\r'), font))
        .fold(0.0, f64::max)
}

#[derive(Clone, Copy)]
struct ComputedFontMetrics {
    height: f64,
    ascent: f64,
    descent: f64,
    leading: f64,
    average: f64,
    line_spacing: f64,
    underline: f64,
    overline: f64,
    strike: f64,
    line_width: f64,
}

impl ComputedFontMetrics {
    fn fallback(font: &FontSpec) -> Self {
        let height = font.pixel_size.max(1.0) * 1.2;
        let ascent = height * 0.8;
        let descent = height - ascent;
        let leading = font.pixel_size * 0.15;
        Self {
            height,
            ascent,
            descent,
            leading,
            average: font.pixel_size * if font.mono { 0.6 } else { 0.55 },
            line_spacing: height + leading,
            underline: (font.pixel_size * 0.1).max(1.0),
            overline: ascent + leading,
            strike: ascent * 0.5,
            line_width: (font.pixel_size / 16.0).max(1.0),
        }
    }

    fn for_font(font: &FontSpec, shared: &SharedState) -> Self {
        if let Some(metrics) = loaded_font_metrics(font, shared) {
            return metrics;
        }
        Self::fallback(font)
    }
}

fn read_i16_be(bytes: &[u8], offset: usize) -> Option<i16> {
    read_u16_be(bytes, offset).map(|v| v as i16)
}

fn font_table<'a>(bytes: &'a [u8], tag: &[u8; 4]) -> Option<&'a [u8]> {
    if bytes.len() < 12 {
        return None;
    }
    let magic = &bytes[0..4];
    if magic != [0x00, 0x01, 0x00, 0x00]
        && magic != b"OTTO"
        && magic != b"true"
        && magic != b"typ1"
    {
        return None;
    }
    let num_tables = read_u16_be(bytes, 4)? as usize;
    for index in 0..num_tables {
        let record = 12 + index * 16;
        if record + 16 > bytes.len() {
            break;
        }
        if &bytes[record..record + 4] == tag {
            let offset = read_u32_be(bytes, record + 8)? as usize;
            let length = read_u32_be(bytes, record + 12)? as usize;
            let end = offset.checked_add(length)?.min(bytes.len());
            return bytes.get(offset..end);
        }
    }
    None
}

fn parse_loaded_font_metrics(bytes: &[u8], font: &FontSpec) -> Option<ComputedFontMetrics> {
    let head = font_table(bytes, b"head")?;
    let units_per_em = read_u16_be(head, 18)? as f64;
    if units_per_em <= 0.0 {
        return None;
    }
    let hhea = font_table(bytes, b"hhea")?;
    let mut ascender = read_i16_be(hhea, 4)? as f64;
    let mut descender = read_i16_be(hhea, 6)? as f64;
    let mut line_gap = read_i16_be(hhea, 8).unwrap_or(0) as f64;
    if let Some(os2) = font_table(bytes, b"OS/2") {
        let selection = read_u16_be(os2, 62).unwrap_or(0);
        if selection & 0x80 != 0 {
            if let (Some(ta), Some(td)) = (read_i16_be(os2, 68), read_i16_be(os2, 70)) {
                if ta != 0 {
                    ascender = ta as f64;
                    descender = td as f64;
                    line_gap = read_i16_be(os2, 72).unwrap_or(0) as f64;
                }
            }
        }
    }
    let pixel_size = font.pixel_size.max(1.0);
    let scale = pixel_size / units_per_em;
    let ascent = (ascender * scale).max(0.0);
    let descent = (-descender * scale).max(0.0);
    let leading = (line_gap * scale).max(0.0);
    if ascent + descent <= 0.0 {
        return None;
    }
    let height = ascent + descent + leading;
    let post = font_table(bytes, b"post");
    let underline_offset = post
        .and_then(|t| read_i16_be(t, 8))
        .map(|v| (v as f64 * scale).abs())
        .unwrap_or(pixel_size * 0.1);
    let underline_thickness = post
        .and_then(|t| read_i16_be(t, 10))
        .map(|v| (v as f64 * scale).abs())
        .unwrap_or(pixel_size / 16.0);
    let is_fixed = post
        .and_then(|t| read_u32_be(t, 12))
        .map(|v| v != 0)
        .unwrap_or(false);
    let os2 = font_table(bytes, b"OS/2");
    let average_from_os2 = os2
        .and_then(|t| read_i16_be(t, 2))
        .filter(|v| *v > 0)
        .map(|v| v as f64 * scale);
    let strike_from_os2 = os2.and_then(|t| {
        let pos = read_i16_be(t, 26)? as f64 * scale;
        let size = read_i16_be(t, 28).unwrap_or(0) as f64 * scale;
        Some((pos.abs(), size.abs()))
    });
    let mono = font.mono || is_fixed;
    let average = average_from_os2.unwrap_or(pixel_size * if mono { 0.6 } else { 0.55 });
    let line_width = underline_thickness
        .max(strike_from_os2.map(|(_, s)| s).unwrap_or(0.0))
        .max(1.0);
    let underline = underline_offset.max(1.0);
    let strike = strike_from_os2
        .map(|(p, _)| p)
        .filter(|p| *p > 0.0)
        .unwrap_or(ascent * 0.5)
        .max(1.0);
    Some(ComputedFontMetrics {
        height,
        ascent,
        descent,
        leading,
        average,
        line_spacing: height + leading,
        underline,
        overline: (ascent + leading).max(1.0),
        strike,
        line_width,
    })
}

fn loaded_font_metrics(font: &FontSpec, shared: &SharedState) -> Option<ComputedFontMetrics> {
    if font.family.is_empty() {
        return None;
    }
    let state = shared.borrow();
    for loaded in state.fonts.values() {
        if loaded.name.eq_ignore_ascii_case(&font.family)
            || loaded.source.eq_ignore_ascii_case(&font.family)
        {
            if let Some(metrics) = parse_loaded_font_metrics(&loaded.bytes, font) {
                return Some(metrics);
            }
        }
    }
    None
}

fn font_line_height(font: &FontSpec, shared: &SharedState) -> f64 {
    ComputedFontMetrics::for_font(font, shared).height
}

fn advance_height(text: &str, font: &FontSpec, shared: &SharedState) -> f64 {
    let lines = if text.is_empty() {
        1
    } else {
        text.split('\n').count().max(1)
    };
    lines as f64 * font_line_height(font, shared)
}

fn rect_map(width: f64, height: f64) -> QmlValue {
    let mut map = BTreeMap::new();
    map.insert("x".into(), QmlValue::Number(0.0));
    map.insert("y".into(), QmlValue::Number(0.0));
    map.insert("width".into(), QmlValue::Number(width.max(0.0)));
    map.insert("height".into(), QmlValue::Number(height.max(0.0)));
    QmlValue::Map(map)
}

fn elide_text(text: &str, mode: i32, max_width: f64, font: &FontSpec) -> String {
    if mode == 0 || max_width <= 0.0 || text.is_empty() {
        return text.to_string();
    }
    let flat = text.replace('\n', " ");
    if advance_width(&flat, font) <= max_width {
        return flat;
    }
    let ellipsis = "…";
    let budget = max_width - text_line_width(ellipsis, font);
    if budget <= 0.0 {
        return ellipsis.to_string();
    }
    let chars: Vec<char> = flat.chars().collect();
    match mode {
        1 => {
            let mut out = String::new();
            let mut used = 0.0;
            for ch in chars {
                let width = glyph_advance(ch, font);
                if used + width > budget {
                    break;
                }
                used += width;
                out.push(ch);
            }
            out.push_str(ellipsis);
            out
        }
        2 => {
            let mut suffix = Vec::new();
            let mut used = 0.0;
            for ch in chars.iter().rev() {
                let width = glyph_advance(*ch, font);
                if used + width > budget {
                    break;
                }
                used += width;
                suffix.push(*ch);
            }
            suffix.reverse();
            let mut out = String::from(ellipsis);
            out.extend(suffix);
            out
        }
        3 => {
            let mut left = String::new();
            let mut left_width = 0.0;
            let mut li = 0;
            while li < chars.len() {
                let width = glyph_advance(chars[li], font);
                if left_width + width > budget * 0.5 {
                    break;
                }
                left_width += width;
                left.push(chars[li]);
                li += 1;
            }
            let mut right = Vec::new();
            let mut right_width = 0.0;
            let mut ri = chars.len();
            while ri > li {
                let width = glyph_advance(chars[ri - 1], font);
                if left_width + right_width + width > budget {
                    break;
                }
                right_width += width;
                right.push(chars[ri - 1]);
                ri -= 1;
            }
            right.reverse();
            left.push_str(ellipsis);
            left.extend(right);
            left
        }
        _ => flat,
    }
}

fn font_metric_value(kind: &str, font: &FontSpec, shared: &SharedState) -> QmlValue {
    let metrics = ComputedFontMetrics::for_font(font, shared);
    let value = match kind {
        "height" => metrics.height,
        "ascent" => metrics.ascent,
        "descent" => metrics.descent,
        "leading" => metrics.leading,
        "averageCharacterWidth" => metrics.average,
        "lineSpacing" => metrics.line_spacing,
        "underlinePosition" => metrics.underline,
        "overlinePosition" => metrics.overline,
        "strikeOutPosition" => metrics.strike,
        "lineWidth" => metrics.line_width,
        _ => 0.0,
    };
    QmlValue::Number(value.max(0.0))
}

fn decode_html_entities_simple(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < text.len() {
        if bytes[i] == b'&' {
            if let Some(semi) = text[i..].find(';') {
                if semi > 0 && semi <= 32 {
                    let body = &text[i + 1..i + semi];
                    let decoded = match body {
                        "amp" => Some('&'),
                        "lt" => Some('<'),
                        "gt" => Some('>'),
                        "quot" => Some('"'),
                        "apos" => Some('\''),
                        "nbsp" => Some('\u{00a0}'),
                        _ if body.starts_with("#x") || body.starts_with("#X") => {
                            u32::from_str_radix(&body[2..], 16).ok().and_then(char::from_u32)
                        }
                        _ if body.starts_with('#') => {
                            body[1..].parse::<u32>().ok().and_then(char::from_u32)
                        }
                        _ => None,
                    };
                    if let Some(ch) = decoded {
                        out.push(ch);
                        i += semi + 1;
                        continue;
                    }
                }
            }
        }
        let ch = text[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn strip_basic_rich_markup(markup: &str) -> String {
    let mut out = String::new();
    let mut i = 0;
    while i < markup.len() {
        if markup.as_bytes()[i] == b'<' {
            if let Some(end) = markup[i..].find('>') {
                let body = markup[i + 1..i + end].trim().to_ascii_lowercase();
                if body.starts_with("br") {
                    out.push('\n');
                } else if body.starts_with("p") || body.starts_with("/p") || body.starts_with("div") {
                    if !out.ends_with('\n') {
                        out.push('\n');
                    }
                }
                i += end + 1;
                continue;
            }
        }
        let ch = markup[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    decode_html_entities_simple(&out)
}

fn text_metric_value(
    kind: &str,
    text: &str,
    elide: i32,
    elide_width: f64,
    font: &FontSpec,
    shared: &SharedState,
    format: i32,
) -> QmlValue {
    let processed;
    let text = if matches!(format, 2 | 3) && text.contains('<') {
        processed = strip_basic_rich_markup(text);
        processed.as_str()
    } else {
        text
    };
    let width = advance_width(text, font);
    let height = advance_height(text, font, shared);
    match kind {
        "width" => QmlValue::Number(width),
        "height" => QmlValue::Number(height),
        "advanceWidth" => QmlValue::Number(width),
        "advanceHeight" => QmlValue::Number(height),
        "boundingRect" | "tightBoundingRect" => rect_map(width, height),
        "elidedText" => QmlValue::String(elide_text(text, elide, elide_width, font)),
        "truncated" => QmlValue::Bool(
            elide != 0
                && elide_width > 0.0
                && elide_text(text, elide, elide_width, font) != text,
        ),
        _ => QmlValue::Undefined,
    }
}

fn int_validator_state(bottom: i64, top: i64, input: &str) -> f64 {
    let text = input;
    if text.is_empty() {
        return 1.0; // Intermediate
    }
    if text.trim() != text {
        return 2.0; // Invalid
    }
    if text == "+" || text == "-" {
        return if text == "-" && bottom < 0 { 1.0 } else { 2.0 };
    }
    let negative = text.starts_with('-');
    let digits = text.strip_prefix(['+', '-']).unwrap_or(text);
    if digits.is_empty() || digits.chars().any(|ch| !ch.is_ascii_digit()) {
        return 2.0;
    }
    let parsed = match text.parse::<i64>() {
        Ok(value) => value,
        Err(_) => return 2.0,
    };
    if parsed >= bottom && parsed <= top {
        return 0.0; // Acceptable
    }
    // A value outside the range is still a plausible prefix if appending
    // digits could bring it into [bottom, top].
    let can_prefix = if parsed < bottom {
        if negative {
            parsed.saturating_mul(10) <= top && parsed.saturating_mul(10) >= bottom
        } else {
            let candidate = parsed.saturating_mul(10);
            candidate >= bottom && candidate <= top
        }
    } else {
        // parsed > top
        if negative {
            let candidate = parsed.saturating_mul(10);
            candidate >= bottom && candidate <= top
        } else {
            false
        }
    };
    if can_prefix {
        1.0
    } else {
        2.0
    }
}

fn decode_percent(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    let hex = |byte: u8| -> Option<u8> {
        match byte {
            b'0'..=b'9' => Some(byte - b'0'),
            b'a'..=b'f' => Some(byte - b'a' + 10),
            b'A'..=b'F' => Some(byte - b'A' + 10),
            _ => None,
        }
    };
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex(bytes[i + 1]), hex(bytes[i + 2])) {
                out.push(hi * 16 + lo);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn source_to_path(source: &str) -> String {
    let trimmed = source.trim();
    let without_scheme = if let Some(rest) = trimmed.strip_prefix("file://") {
        let rest = rest.strip_prefix("localhost").unwrap_or(rest);
        if rest.starts_with('/') {
            rest.to_string()
        } else {
            format!("/{rest}")
        }
    } else if let Some(rest) = trimmed.strip_prefix("file:") {
        rest.to_string()
    } else {
        trimmed.to_string()
    };
    decode_percent(&without_scheme)
}

fn resolve_font_path(engine: &Engine, source: &str) -> PathBuf {
    let decoded = source_to_path(source);
    let raw = PathBuf::from(&decoded);
    if raw.is_absolute() {
        return raw;
    }
    let mut candidates = Vec::new();
    if let Some(base) = engine.current_base_dir() {
        candidates.push(base.join(&raw));
    }
    if let Some(root) = engine.shell_root() {
        candidates.push(root.join(&raw));
    }
    candidates.push(raw.clone());
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join(&raw));
    }
    candidates
        .iter()
        .find(|path| path.is_file())
        .cloned()
        .unwrap_or(raw)
}

fn read_u16_be(bytes: &[u8], offset: usize) -> Option<u16> {
    let slice = bytes.get(offset..offset + 2)?;
    Some(u16::from_be_bytes([slice[0], slice[1]]))
}

fn read_u32_be(bytes: &[u8], offset: usize) -> Option<u32> {
    let slice = bytes.get(offset..offset + 4)?;
    Some(u32::from_be_bytes([
        slice[0], slice[1], slice[2], slice[3],
    ]))
}

fn decode_utf16_be(bytes: &[u8]) -> String {
    let mut units = Vec::with_capacity(bytes.len() / 2);
    let mut i = 0;
    while i + 1 < bytes.len() {
        units.push(u16::from_be_bytes([bytes[i], bytes[i + 1]]));
        i += 2;
    }
    String::from_utf16_lossy(&units)
}

fn font_name_table_family(bytes: &[u8], table_offset: usize, table_len: usize) -> Option<String> {
    let end = table_offset.saturating_add(table_len).min(bytes.len());
    if table_offset + 6 > end {
        return None;
    }
    let count = read_u16_be(bytes, table_offset + 2)? as usize;
    let string_offset = table_offset + read_u16_be(bytes, table_offset + 4)? as usize;
    let mut best: Option<(u8, String)> = None;
    for index in 0..count {
        let record = table_offset + 6 + index * 12;
        if record + 12 > end {
            break;
        }
        let platform = read_u16_be(bytes, record)?;
        let encoding = read_u16_be(bytes, record + 2)?;
        let language = read_u16_be(bytes, record + 4)?;
        let name_id = read_u16_be(bytes, record + 6)?;
        let length = read_u16_be(bytes, record + 8)? as usize;
        let offset = read_u16_be(bytes, record + 10)? as usize;
        if name_id != 1 && name_id != 4 {
            continue;
        }
        let start = string_offset.saturating_add(offset);
        let Some(raw) = bytes.get(start..start.saturating_add(length)) else {
            continue;
        };
        let decoded = if platform == 3 || platform == 0 {
            decode_utf16_be(raw)
        } else if platform == 1 && encoding == 0 {
            raw.iter().map(|byte| *byte as char).collect::<String>()
        } else {
            String::from_utf8_lossy(raw).into_owned()
        };
        let decoded = decoded.trim_matches('\0').trim().to_string();
        if decoded.is_empty() {
            continue;
        }
        let priority = match (name_id, platform, language) {
            (1, 3, 0x0409) => 0,
            (1, 3, _) => 1,
            (1, 0, _) => 2,
            (1, 1, 0) => 3,
            (1, 1, _) => 4,
            (4, 3, 0x0409) => 5,
            _ => 6,
        };
        if best.as_ref().is_none_or(|(best_priority, _)| priority < *best_priority) {
            best = Some((priority, decoded));
            if priority == 0 {
                break;
            }
        }
    }
    best.map(|(_, name)| name)
}

fn font_family_from_bytes(bytes: &[u8]) -> Option<String> {
    if bytes.len() < 12 {
        return None;
    }
    let magic = &bytes[0..4];
    let valid = magic == [0x00, 0x01, 0x00, 0x00]
        || magic == b"OTTO"
        || magic == b"true"
        || magic == b"typ1";
    if !valid {
        return None;
    }
    let num_tables = read_u16_be(bytes, 4)? as usize;
    for index in 0..num_tables {
        let record = 12 + index * 16;
        if record + 16 > bytes.len() {
            break;
        }
        if &bytes[record..record + 4] == b"name" {
            let offset = read_u32_be(bytes, record + 8)? as usize;
            let length = read_u32_be(bytes, record + 12)? as usize;
            return font_name_table_family(bytes, offset, length);
        }
    }
    None
}

fn load_font_source(
    engine: &Engine,
    shared: &SharedState,
    source: &str,
) -> (f64, String) {
    let trimmed = source.trim();
    if trimmed.is_empty() {
        return (FONT_LOADER_NULL, String::new());
    }
    let decoded = source_to_path(trimmed);
    let path = resolve_font_path(engine, trimmed);
    let path_key = path.to_string_lossy().into_owned();
    let virtual_bytes = {
        let state = shared.borrow();
        state
            .files
            .get(trimmed)
            .or_else(|| state.files.get(&decoded))
            .or_else(|| state.files.get(&path_key))
            .cloned()
    };
    let bytes = virtual_bytes.or_else(|| std::fs::read(&path).ok());
    let Some(bytes) = bytes else {
        return (FONT_LOADER_ERROR, String::new());
    };
    let name_from_meta = font_family_from_bytes(&bytes);
    let stem = path
        .file_stem()
        .or_else(|| Path::new(&decoded).file_stem())
        .map(|stem| stem.to_string_lossy().into_owned())
        .filter(|stem| !stem.is_empty())
        .unwrap_or_else(|| trimmed.to_string());
    let name = name_from_meta.unwrap_or(stem);
    shared.borrow_mut().fonts.insert(
        path_key,
        LoadedFont {
            name: name.clone(),
            source: trimmed.to_string(),
            bytes,
        },
    );
    (FONT_LOADER_READY, name)
}

/// Install native behavior for QtQuick text/font metrics, FontLoader,
/// IntValidator and TextInput validation.
pub(crate) fn register_qtquick_metric_hooks(engine: &mut Engine, shared: SharedState) {
    {
        let shared = shared.clone();
        engine.install_native_function("__kani_text_metric", move |_engine, args| {
            let kind = metric_string(args.first());
            let text = metric_string(args.get(1));
            let elide = metric_number(args.get(2)).unwrap_or(0.0).round() as i32;
            let elide_width = metric_number(args.get(3)).unwrap_or(0.0);
            let font = FontSpec::from_args(args, 6);
            let format = metric_number(args.get(14)).unwrap_or(0.0).round() as i32;
            Ok(text_metric_value(&kind, &text, elide, elide_width, &font, &shared, format))
        });
    }
    {
        let shared = shared.clone();
        engine.install_native_function("__kani_font_metric", move |_engine, args| {
            let kind = metric_string(args.first());
            let font = FontSpec::from_args(args, 2);
            Ok(font_metric_value(&kind, &font, &shared))
        });
    }
    engine.install_native_function("__kani_input_mask_complete", |_engine, args| {
        let text = metric_string(args.first());
        let mask = metric_string(args.get(1));
        Ok(QmlValue::Bool(kani_input_mask_complete(&text, &mask)))
    });
    {
        let shared_get = shared.clone();
        engine.install_native_function("__kani_clipboard_get", move |_engine, _args| {
            Ok(QmlValue::String(shared_get.borrow().clipboard.clone()))
        });
        let shared_set = shared.clone();
        engine.install_native_function("__kani_clipboard_set", move |_engine, args| {
            let text = metric_string(args.first());
            shared_set.borrow_mut().clipboard = text.clone();
            Ok(QmlValue::Undefined)
        });
    }

    engine.register_native_factory("TextMetrics", |engine, object| {
        let fields = font_fields_expr();
        for property in [
            "width",
            "height",
            "advanceWidth",
            "advanceHeight",
            "boundingRect",
            "tightBoundingRect",
            "elidedText",
            "truncated",
        ] {
            let expression = format!(
                "__kani_text_metric(\"{property}\", text, elide, elideWidth, horizontalAlignment, {fields}, textFormat)"
            );
            let _ = engine.add_binding(object, property, expression);
        }
    });

    let font_metrics_shared = shared.clone();
    engine.register_native_factory("FontMetrics", move |engine, object| {
        let fields = font_fields_expr();
        for property in [
            "height",
            "ascent",
            "descent",
            "leading",
            "averageCharacterWidth",
            "lineSpacing",
            "underlinePosition",
            "overlinePosition",
            "strikeOutPosition",
            "lineWidth",
        ] {
            let expression = format!("__kani_font_metric(\"{property}\", {fields})");
            let _ = engine.add_binding(object, property, expression);
        }
        for method in ["advanceWidth", "horizontalAdvance"] {
            engine.register_native_method(object, method, move |engine, object, args| {
                let font = font_from_property(engine, object, "font");
                let text = metric_string(args.first());
                Ok(QmlValue::Number(advance_width(&text, &font)))
            });
        }
        for method in ["boundingRect", "tightBoundingRect"] {
            let shared = font_metrics_shared.clone();
            engine.register_native_method(object, method, move |engine, object, args| {
                let font = font_from_property(engine, object, "font");
                let text = metric_string(args.first());
                Ok(rect_map(
                    advance_width(&text, &font),
                    advance_height(&text, &font, &shared),
                ))
            });
        }
        engine.register_native_method(object, "elidedText", move |engine, object, args| {
            let font = font_from_property(engine, object, "font");
            let text = metric_string(args.first());
            let mode = metric_number(args.get(1)).unwrap_or(0.0).round() as i32;
            let width = metric_number(args.get(2)).unwrap_or(0.0);
            Ok(QmlValue::String(elide_text(&text, mode, width, &font)))
        });
    });

    engine.register_native_factory("IntValidator", |engine, object| {
        engine.register_native_method(object, "validate", |engine, object, args| {
            let bottom = engine
                .get_property(object, "bottom")
                .ok()
                .and_then(|value| metric_number(Some(&value)))
                .unwrap_or(i32::MIN as f64)
                .trunc() as i64;
            let top = engine
                .get_property(object, "top")
                .ok()
                .and_then(|value| metric_number(Some(&value)))
                .unwrap_or(i32::MAX as f64)
                .trunc() as i64;
            let input = metric_string(args.first());
            let (bottom, top) = if bottom <= top {
                (bottom, top)
            } else {
                (top, bottom)
            };
            Ok(QmlValue::Number(int_validator_state(bottom, top, &input)))
        });
        engine.register_native_method(object, "hasPartial", |engine, object, args| {
            let bottom = engine
                .get_property(object, "bottom")
                .ok()
                .and_then(|value| metric_number(Some(&value)))
                .unwrap_or(i32::MIN as f64)
                .trunc() as i64;
            let top = engine
                .get_property(object, "top")
                .ok()
                .and_then(|value| metric_number(Some(&value)))
                .unwrap_or(i32::MAX as f64)
                .trunc() as i64;
            let input = metric_string(args.first());
            let (bottom, top) = if bottom <= top {
                (bottom, top)
            } else {
                (top, bottom)
            };
            Ok(QmlValue::Bool(
                int_validator_state(bottom, top, &input).round() as i32 == 1,
            ))
        });
    });

    engine.register_native_factory("TextInput", |engine, object| {
        let _ = engine.add_binding(
            object,
            "acceptableInput",
            "text.length <= maxLength && (inputMask.length === 0 || __kani_input_mask_complete(text, inputMask)) && (validator ? (validator.validate ? (validator.bottom === validator.bottom && validator.top === validator.top && validator.validate(text) === 0) : true) : true)",
        );
    });

    let shared_for_fonts = shared.clone();
    engine.register_native_factory("FontLoader", move |engine, object| {
        let shared = shared_for_fonts.clone();
        engine.register_native_property_listener(
            object,
            "source",
            move |engine, object, _name, value| {
                let source = value.to_js_string();
                let (status, name) = load_font_source(engine, &shared, &source);
                let _ = engine.set_property(object, "status", QmlValue::Number(status));
                let _ = engine.set_property(object, "name", QmlValue::String(name));
            },
        );
    });

    register_media_hooks(engine, shared);
}

fn media_base_dir(engine: &Engine) -> Option<PathBuf> {
    engine
        .current_base_dir()
        .or_else(|| engine.shell_root().map(Path::to_path_buf))
}

fn media_number(value: &QmlValue) -> f64 {
    match value {
        QmlValue::Number(n) => *n,
        QmlValue::Bool(b) => {
            if *b {
                1.0
            } else {
                0.0
            }
        }
        QmlValue::String(s) => s.trim().parse().unwrap_or(0.0),
        _ => 0.0,
    }
}

fn media_bool(value: &QmlValue) -> bool {
    match value {
        QmlValue::Bool(b) => *b,
        QmlValue::Number(n) => *n != 0.0,
        QmlValue::String(s) => !s.is_empty() && s != "false" && s != "0",
        _ => false,
    }
}

fn media_apply_props(engine: &mut Engine, object: ObjectId, updates: &[(String, QmlValue)]) {
    for (name, value) in updates {
        let current = engine.get_property(object, name).ok();
        if current.as_ref() != Some(value) {
            let _ = engine.set_property(object, name, value.clone());
        }
    }
}

fn media_error_args(code: i64, message: &str) -> Vec<QmlValue> {
    vec![
        QmlValue::Number(code as f64),
        QmlValue::String(message.to_string()),
    ]
}

fn player_source_hook(
    engine: &mut Engine,
    object: ObjectId,
    rc: &std::rc::Rc<std::cell::RefCell<crate::state::PlayerState>>,
    source: &str,
) {
    let base_dir = media_base_dir(engine);
    let (updates, error) = {
        let mut state = rc.borrow_mut();
        let old_error = state.error;
        let updates = state.load(source, base_dir.as_deref());
        let error = if state.error != old_error {
            Some((state.error, state.error_string.clone()))
        } else {
            None
        };
        (updates, error)
    };
    media_apply_props(engine, object, &updates);
    if let Some((code, message)) = error {
        let _ = engine.emit_signal_now(object, "errorOccurred", media_error_args(code, &message));
    }
}

fn player_action<F>(
    engine: &mut Engine,
    object: ObjectId,
    rc: &std::rc::Rc<std::cell::RefCell<crate::state::PlayerState>>,
    action: F,
) where
    F: FnOnce(&mut crate::state::PlayerState) -> Vec<(String, QmlValue)>,
{
    let (updates, error) = {
        let mut state = rc.borrow_mut();
        let old_error = state.error;
        let updates = action(&mut state);
        let error = if state.error != old_error {
            Some((state.error, state.error_string.clone()))
        } else {
            None
        };
        (updates, error)
    };
    media_apply_props(engine, object, &updates);
    if let Some((code, message)) = error {
        let _ = engine.emit_signal_now(object, "errorOccurred", media_error_args(code, &message));
    }
}

fn animated_action<F>(
    engine: &mut Engine,
    object: ObjectId,
    rc: &std::rc::Rc<std::cell::RefCell<crate::state::AnimatedState>>,
    action: F,
) where
    F: FnOnce(&mut crate::state::AnimatedState) -> Vec<(String, QmlValue)>,
{
    let updates = {
        let mut state = rc.borrow_mut();
        action(&mut state)
    };
    media_apply_props(engine, object, &updates);
}

fn register_player_methods(
    engine: &mut Engine,
    object: ObjectId,
    rc: &std::rc::Rc<std::cell::RefCell<crate::state::PlayerState>>,
) {
    for method in ["play", "pause", "stop", "togglePlayback"] {
        let rc = rc.clone();
        engine.register_native_method(object, method, move |engine, object, _args| {
            match method {
                "play" => player_action(engine, object, &rc, |state| state.play()),
                "pause" => player_action(engine, object, &rc, |state| state.pause()),
                "stop" => player_action(engine, object, &rc, |state| state.stop()),
                "togglePlayback" => player_action(engine, object, &rc, |state| {
                    if state.phase == crate::state::PlaybackPhase::Playing {
                        state.pause()
                    } else {
                        state.play()
                    }
                }),
                _ => {}
            }
            Ok(QmlValue::Undefined)
        });
    }
    {
        let rc = rc.clone();
        engine.register_native_method(object, "setPosition", move |engine, object, args| {
            let position = args.first().map(media_number).unwrap_or(0.0).max(0.0) as u64;
            player_action(engine, object, &rc, |state| state.set_position(position));
            Ok(QmlValue::Undefined)
        });
    }
    {
        let rc = rc.clone();
        engine.register_native_method(object, "seek", move |engine, object, args| {
            let offset = args.first().map(media_number).unwrap_or(0.0);
            player_action(engine, object, &rc, |state| {
                let current = state.position_ms as f64;
                let target = (current + offset).max(0.0) as u64;
                state.set_position(target)
            });
            Ok(QmlValue::Undefined)
        });
    }
}

fn register_player_object(
    engine: &mut Engine,
    object: ObjectId,
    shared: SharedState,
    is_video_item: bool,
) {
    use crate::state::{MediaEntry, PlayerState};
    use std::cell::RefCell;
    use std::rc::Rc;

    let slot = crate::state::alloc_live_frame_slot();
    let mut state = PlayerState::new();
    let _ = is_video_item;
    state.frame_slot = slot;
    let rc = Rc::new(RefCell::new(state));
    shared.borrow_mut().media.insert(object, MediaEntry::Player(rc.clone()));

    engine.add_native_property(
        object,
        "__kaniFrameSlot",
        PropertyKind::Int,
        QmlValue::Number(slot as f64),
        true,
    );
    let _ = engine.set_property(object, "__kaniFrameSlot", QmlValue::Number(slot as f64));

    // Source.
    {
        let rc = rc.clone();
        engine.register_native_property_listener(object, "source", move |engine, object, _name, value| {
            let source = value.to_js_string();
            player_source_hook(engine, object, &rc, &source);
            register_player_methods(engine, object, &rc);
        });
    }
    // autoPlay.
    {
        let rc = rc.clone();
        engine.register_native_property_listener(object, "autoPlay", move |engine, object, _name, value| {
            let auto = media_bool(value);
            let play = {
                let mut state = rc.borrow_mut();
                state.auto_play = auto;
                auto && state.is_loaded()
            };
            if play {
                player_action(engine, object, &rc, |state| state.play());
            }
        });
    }
    // loops (loops < 0 = Infinite).
    {
        let rc = rc.clone();
        engine.register_native_property_listener(object, "loops", move |_engine, _object, _name, value| {
            rc.borrow_mut().loops = media_number(value).round() as i64;
        });
    }
    // playbackRate.
    {
        let rc = rc.clone();
        engine.register_native_property_listener(object, "playbackRate", move |_engine, _object, _name, value| {
            let rate = media_number(value);
            rc.borrow_mut().playback_rate = if rate.is_finite() && rate > 0.0 { rate } else { 0.0 };
        });
    }
    // volume.
    {
        let rc = rc.clone();
        engine.register_native_property_listener(object, "volume", move |_engine, _object, _name, value| {
            let volume = media_number(value);
            rc.borrow_mut().volume = if volume.is_finite() { volume.clamp(0.0, 1.0) as f32 } else { 0.0 };
        });
    }
    // muted.
    {
        let rc = rc.clone();
        engine.register_native_property_listener(object, "muted", move |_engine, _object, _name, value| {
            rc.borrow_mut().muted = media_bool(value);
        });
    }
    // playing.
    {
        let rc = rc.clone();
        engine.register_native_property_listener(object, "playing", move |engine, object, _name, value| {
            let want_play = media_bool(value);
            let should_play = {
                let state = rc.borrow();
                want_play && state.phase != crate::state::PlaybackPhase::Playing && state.is_loaded()
            };
            let should_pause = {
                let state = rc.borrow();
                !want_play && state.phase == crate::state::PlaybackPhase::Playing
            };
            if should_play {
                player_action(engine, object, &rc, |state| state.play());
            } else if should_pause {
                player_action(engine, object, &rc, |state| state.pause());
            }
        });
    }
    // paused.
    {
        let rc = rc.clone();
        engine.register_native_property_listener(object, "paused", move |engine, object, _name, value| {
            let want_pause = media_bool(value);
            let should_pause = {
                let state = rc.borrow();
                want_pause && state.phase == crate::state::PlaybackPhase::Playing
            };
            let should_resume = {
                let state = rc.borrow();
                !want_pause && state.phase == crate::state::PlaybackPhase::Paused
            };
            if should_pause {
                player_action(engine, object, &rc, |state| state.pause());
            } else if should_resume {
                player_action(engine, object, &rc, |state| state.play());
            }
        });
    }
    // videoOutput link.
    {
        let rc = rc.clone();
        engine.register_native_property_listener(object, "videoOutput", move |_engine, _object, _name, value| {
            rc.borrow_mut().video_output = match value {
                QmlValue::Object(id) => Some(*id),
                _ => None,
            };
        });
    }
    // Methods (also refreshed by the flush hook because service factories
    // install no-op stubs on MediaPlayer later during runtime construction).
    register_player_methods(engine, object, &rc);
    // Cleanup on destroy/reload.
    {
        let shared = shared.clone();
        engine.register_native_destroy_hook(object, move |_engine, _object| {
            crate::state::clear_live_frame_slot(slot);
            shared.borrow_mut().media.remove(&object);
        });
    }
}

fn register_animated_object(engine: &mut Engine, object: ObjectId, shared: SharedState) {
    use crate::state::{AnimatedState, MediaEntry};
    use std::cell::RefCell;
    use std::rc::Rc;

    let slot = crate::state::alloc_live_frame_slot();
    let mut state = AnimatedState::new();
    state.frame_slot = slot;
    let rc = Rc::new(RefCell::new(state));
    shared.borrow_mut().media.insert(object, MediaEntry::Animated(rc.clone()));
    engine.add_native_property(
        object,
        "__kaniFrameSlot",
        PropertyKind::Int,
        QmlValue::Number(slot as f64),
        true,
    );
    let _ = engine.set_property(object, "__kaniFrameSlot", QmlValue::Number(slot as f64));

    {
        let rc = rc.clone();
        engine.register_native_property_listener(object, "source", move |engine, object, _name, value| {
            let source = value.to_js_string();
            let base_dir = media_base_dir(engine);
            let updates = rc.borrow_mut().load(&source, base_dir.as_deref());
            media_apply_props(engine, object, &updates);
        });
    }
    {
        let rc = rc.clone();
        engine.register_native_property_listener(object, "playing", move |_engine, _object, _name, value| {
            rc.borrow_mut().playing = media_bool(value);
        });
    }
    {
        let rc = rc.clone();
        engine.register_native_property_listener(object, "paused", move |_engine, _object, _name, value| {
            rc.borrow_mut().paused = media_bool(value);
        });
    }
    {
        let rc = rc.clone();
        engine.register_native_property_listener(object, "loops", move |_engine, _object, _name, value| {
            rc.borrow_mut().loops = media_number(value).round() as i64;
        });
    }
    {
        let rc = rc.clone();
        engine.register_native_property_listener(object, "speed", move |_engine, _object, _name, value| {
            let speed = media_number(value);
            rc.borrow_mut().speed = if speed.is_finite() && speed > 0.0 { speed } else { 0.0 };
        });
    }
    {
        let rc = rc.clone();
        engine.register_native_property_listener(object, "currentFrame", move |engine, object, _name, value| {
            let frame = media_number(value).round() as i64;
            let should_set = {
                let state = rc.borrow();
                state.is_loaded() && state.current_frame != frame
            };
            if should_set {
                animated_action(engine, object, &rc, |state| state.set_frame(frame));
            }
        });
    }
    {
        let shared = shared.clone();
        engine.register_native_destroy_hook(object, move |_engine, _object| {
            crate::state::clear_live_frame_slot(slot);
            shared.borrow_mut().media.remove(&object);
        });
    }
}

fn register_output_object(engine: &mut Engine, object: ObjectId, shared: SharedState) {
    use crate::state::{MediaEntry, OutputState};
    use std::cell::RefCell;
    use std::rc::Rc;

    let slot = crate::state::alloc_live_frame_slot();
    let rc = Rc::new(RefCell::new(OutputState::new(slot)));
    shared.borrow_mut().media.insert(object, MediaEntry::Output(rc.clone()));
    engine.add_native_property(
        object,
        "__kaniFrameSlot",
        PropertyKind::Int,
        QmlValue::Number(slot as f64),
        true,
    );
    let _ = engine.set_property(object, "__kaniFrameSlot", QmlValue::Number(slot as f64));
    {
        let rc = rc.clone();
        engine.register_native_property_listener(object, "source", move |_engine, _object, _name, value| {
            rc.borrow_mut().source = crate::state::MediaRef::from_value(value);
        });
    }
    // Optional direct source string support also loads through a linked player
    // only when a matching player exists; otherwise leave the sink empty.
    {
        let shared = shared.clone();
        engine.register_native_destroy_hook(object, move |_engine, _object| {
            crate::state::clear_live_frame_slot(slot);
            shared.borrow_mut().media.remove(&object);
        });
    }
}

fn register_relay_object(engine: &mut Engine, object: ObjectId, shared: SharedState) {
    use crate::state::{MediaEntry, RelayState};
    use std::cell::RefCell;
    use std::rc::Rc;

    let slot = crate::state::alloc_live_frame_slot();
    let rc = Rc::new(RefCell::new(RelayState::new(slot)));
    shared.borrow_mut().media.insert(object, MediaEntry::Relay(rc.clone()));
    engine.add_native_property(
        object,
        "__kaniFrameSlot",
        PropertyKind::Int,
        QmlValue::Number(slot as f64),
        true,
    );
    let _ = engine.set_property(object, "__kaniFrameSlot", QmlValue::Number(slot as f64));
    {
        let rc = rc.clone();
        engine.register_native_property_listener(object, "source", move |_engine, _object, _name, value| {
            rc.borrow_mut().source = crate::state::MediaRef::from_value(value);
        });
    }
    {
        let rc = rc.clone();
        engine.register_native_property_listener(object, "sink", move |_engine, _object, _name, value| {
            rc.borrow_mut().sink = match value {
                QmlValue::Object(id) => Some(*id),
                _ => None,
            };
        });
    }
    {
        let rc = rc.clone();
        engine.register_native_property_listener(object, "paused", move |_engine, _object, _name, value| {
            rc.borrow_mut().paused = media_bool(value);
        });
    }
    {
        let rc = rc.clone();
        engine.register_native_property_listener(object, "maxFps", move |_engine, _object, _name, value| {
            let fps = media_number(value);
            rc.borrow_mut().max_fps = if fps.is_finite() && fps > 0.0 { fps } else { 0.0 };
        });
    }
    {
        let shared = shared.clone();
        engine.register_native_destroy_hook(object, move |_engine, _object| {
            crate::state::clear_live_frame_slot(slot);
            shared.borrow_mut().media.remove(&object);
        });
    }
}

fn register_media_hooks(engine: &mut Engine, shared: SharedState) {
    for type_name in ["MediaPlayer", "Video"] {
        let shared = shared.clone();
        engine.register_native_factory(type_name, move |engine, object| {
            let is_video_item = engine.type_name(object) == Some("Video");
            register_player_object(engine, object, shared.clone(), is_video_item);
        });
    }
    {
        let shared = shared.clone();
        engine.register_native_factory("AnimatedImage", move |engine, object| {
            register_animated_object(engine, object, shared.clone());
        });
    }
    {
        let shared = shared.clone();
        engine.register_native_factory("VideoOutput", move |engine, object| {
            register_output_object(engine, object, shared.clone());
        });
    }
    {
        let shared = shared.clone();
        engine.register_native_factory("VideoFrameRelay", move |engine, object| {
            register_relay_object(engine, object, shared.clone());
        });
    }

    // Advance all media objects once per flush when the engine clock advanced
    // (Engine::tick always ends with a flush).
    engine.register_native_flush_hook(move |engine| {
        use crate::state::MediaEntry;
        use std::cell::Cell;
        thread_local! {
            static IN_HOOK: Cell<bool> = const { Cell::new(false) };
        }
        if IN_HOOK.with(|flag| flag.get()) {
            return;
        }
        IN_HOOK.with(|flag| flag.set(true));

        let clock = engine.clock_ms();
        let (delta, entries, slot_map) = {
            let mut shared_state = shared.borrow_mut();
            let delta = if !shared_state.media_has_clock {
                shared_state.media_has_clock = true;
                shared_state.media_last_clock_ms = clock;
                0u64
            } else {
                let dt = (clock - shared_state.media_last_clock_ms).max(0.0);
                shared_state.media_last_clock_ms = clock;
                dt.round() as u64
            };
            let entries: Vec<(ObjectId, MediaEntry)> = shared_state
                .media
                .iter()
                .map(|(id, entry)| (*id, entry.clone()))
                .collect();
            let slot_map: std::collections::HashMap<ObjectId, u64> = entries
                .iter()
                .map(|(id, entry)| (*id, entry.frame_slot()))
                .collect();
            (delta, entries, slot_map)
        };

        // Phase 1: advance players/animated images and apply their property updates.
        let mut player_links: Vec<(u64, Option<ObjectId>)> = Vec::new();
        for (object, entry) in &entries {
            match entry {
                MediaEntry::Player(rc) => {
                    register_player_methods(engine, *object, rc);
                    let (updates, error, link) = {
                        let mut state = rc.borrow_mut();
                        let old_error = state.error;
                        let updates = if delta > 0 {
                            state.tick(delta)
                        } else {
                            Vec::new()
                        };
                        let error = if state.error != old_error {
                            Some((state.error, state.error_string.clone()))
                        } else {
                            None
                        };
                        let link = (state.frame_slot, state.video_output);
                        (updates, error, link)
                    };
                    player_links.push(link);
                    media_apply_props(engine, *object, &updates);
                    if let Some((code, message)) = error {
                        let _ = engine.emit_signal_now(
                            *object,
                            "errorOccurred",
                            media_error_args(code, &message),
                        );
                    }
                }
                MediaEntry::Animated(rc) => {
                    let updates = {
                        let mut state = rc.borrow_mut();
                        if delta > 0 {
                            state.tick(delta)
                        } else {
                            Vec::new()
                        }
                    };
                    media_apply_props(engine, *object, &updates);
                }
                _ => {}
            }
        }

        // Phase 2: propagate frames to players' videoOutput targets and
        // resolved VideoOutput/VideoFrameRelay sources.
        let mut frame_changed: Vec<ObjectId> = Vec::new();
        for (player_slot, target) in &player_links {
            let Some(target_obj) = target else { continue };
            let Some(target_slot) = slot_map.get(target_obj) else { continue };
            if let Some(frame) = crate::state::live_frame(*player_slot) {
                let seq = frame.sequence;
                let already = entries.iter().find_map(|(id, entry)| {
                    if id == target_obj {
                        match entry {
                            MediaEntry::Output(rc) => Some(rc.borrow().last_source_seq == seq),
                            MediaEntry::Relay(rc) => Some(rc.borrow().last_source_seq == seq),
                            _ => None,
                        }
                    } else {
                        None
                    }
                }).unwrap_or(false);
                if already {
                    continue;
                }
                let width = frame.width;
                let height = frame.height;
                crate::state::store_live_frame(*target_slot, frame);
                for (id, entry) in &entries {
                    if id != target_obj {
                        continue;
                    }
                    match entry {
                        MediaEntry::Output(rc) => rc.borrow_mut().last_source_seq = seq,
                        MediaEntry::Relay(rc) => {
                            let mut state = rc.borrow_mut();
                            state.last_source_seq = seq;
                            state.ready = true;
                        }
                        _ => {}
                    }
                }
                frame_changed.push(*target_obj);
                let mut sink = std::collections::BTreeMap::new();
                sink.insert("ready".into(), QmlValue::Bool(true));
                sink.insert("width".into(), QmlValue::Number(width as f64));
                sink.insert("height".into(), QmlValue::Number(height as f64));
                let _ = engine.set_property(*target_obj, "videoSink", QmlValue::Map(sink));
            } else if crate::state::live_frame(*target_slot).is_some() {
                crate::state::clear_live_frame_slot(*target_slot);
                let _ = engine.set_property(*target_obj, "videoSink", QmlValue::Undefined);
            }
        }
        for (object, entry) in &entries {
            match entry {
                MediaEntry::Output(rc) => {
                    let (source, slot, last_seq) = {
                        let state = rc.borrow();
                        (state.source.clone(), state.frame_slot, state.last_source_seq)
                    };
                    let source_slot = match &source {
                        crate::state::MediaRef::Object(id) => slot_map.get(id).copied(),
                        crate::state::MediaRef::String(source) => {
                            crate::state::find_frame_slot_by_source(
                                &shared.borrow().media,
                                source,
                            )
                        }
                        crate::state::MediaRef::None => None,
                    };
                    let Some(source_slot) = source_slot else { continue };
                    if source_slot == slot {
                        continue;
                    }
                    if let Some(frame) = crate::state::live_frame(source_slot) {
                        if frame.sequence != last_seq {
                            let seq = frame.sequence;
                            crate::state::store_live_frame(slot, frame);
                            rc.borrow_mut().last_source_seq = seq;
                            frame_changed.push(*object);
                        }
                    }
                }
                MediaEntry::Relay(rc) => {
                    let (source, slot, sink, paused, max_fps, last_seq, last_clock, ready) = {
                        let state = rc.borrow();
                        (
                            state.source.clone(),
                            state.frame_slot,
                            state.sink,
                            state.paused,
                            state.max_fps,
                            state.last_source_seq,
                            state.last_copy_clock,
                            state.ready,
                        )
                    };
                    if paused {
                        continue;
                    }
                    let source_slot = match &source {
                        crate::state::MediaRef::Object(id) => slot_map.get(id).copied(),
                        crate::state::MediaRef::String(source) => {
                            crate::state::find_frame_slot_by_source(
                                &shared.borrow().media,
                                source,
                            )
                        }
                        crate::state::MediaRef::None => None,
                    };
                    let Some(source_slot) = source_slot else { continue };
                    if source_slot == slot {
                        continue;
                    }
                    if let Some(frame) = crate::state::live_frame(source_slot) {
                        let seq_changed = frame.sequence != last_seq;
                        let interval_ms = if max_fps > 0.0 { 1000.0 / max_fps } else { 0.0 };
                        let due = !ready
                            || last_clock == 0.0
                            || interval_ms <= 0.0
                            || clock - last_clock >= interval_ms - 0.001;
                        if seq_changed && due {
                            let seq = frame.sequence;
                            crate::state::store_live_frame(slot, frame.clone());
                            if let Some(sink_obj) = sink {
                                if let Some(sink_slot) = slot_map.get(&sink_obj) {
                                    crate::state::store_live_frame(*sink_slot, frame);
                                }
                            }
                            {
                                let mut state = rc.borrow_mut();
                                state.last_source_seq = seq;
                                state.last_copy_clock = clock;
                                state.ready = true;
                            }
                            if !ready {
                                let _ = engine.set_property(*object, "ready", QmlValue::Bool(true));
                            }
                            frame_changed.push(*object);
                        }
                    }
                }
                _ => {}
            }
        }
        // Deduplicate and emit frameChanged once per object. Only emit for
        // objects that actually have a frame slot.
        frame_changed.sort();
        frame_changed.dedup();
        for object in frame_changed {
            if engine.get_property(object, "__kaniFrameSlot").is_ok() {
                let _ = engine.emit_signal_now(object, "frameChanged", Vec::new());
            }
        }

        IN_HOOK.with(|flag| flag.set(false));
    });
}


fn kani_input_mask_is_placeholder(ch: char) -> bool {
    matches!(
        ch,
        '9' | '0' | 'A' | 'a' | 'N' | 'n' | 'X' | 'x' | 'D' | 'd' | '#' | 'H' | 'h' | 'B' | 'b'
    )
}

fn kani_input_mask_char_matches(mask: char, ch: char) -> bool {
    match mask {
        '9' | '0' | 'D' | 'd' => ch.is_ascii_digit(),
        'A' | 'a' => ch.is_ascii_alphabetic(),
        'N' | 'n' => ch.is_ascii_alphanumeric(),
        'X' | 'x' => !ch.is_control(),
        '#' => ch.is_ascii_digit() || ch == '-' || ch == '+',
        'H' | 'h' => ch.is_ascii_hexdigit(),
        'B' | 'b' => ch == '0' || ch == '1',
        _ => ch == mask,
    }
}

fn kani_input_mask_complete(text: &str, mask: &str) -> bool {
    if mask.is_empty() {
        return true;
    }
    let mask_chars: Vec<char> = mask.chars().take_while(|ch| *ch != ';').collect();
    let text_chars: Vec<char> = text.chars().collect();
    if text_chars.len() != mask_chars.len() {
        return false;
    }
    for (ch, mask_ch) in text_chars.iter().zip(mask_chars.iter()) {
        if kani_input_mask_is_placeholder(*mask_ch) {
            if !kani_input_mask_char_matches(*mask_ch, *ch) {
                return false;
            }
        } else if mask_ch != ch {
            return false;
        }
    }
    true
}


impl crate::Runtime {
    /// Advance the headless engine clock and fire due timers/animations.
    pub fn tick(&mut self, dt_ms: f64) {
        self.engine_mut().tick(dt_ms);
    }

    /// Dispatch a headless key press through the focused item.
    pub fn dispatch_key(&mut self, key: u32, text: &str, modifiers: u32) -> bool {
        self.engine_mut().dispatch_key(key, text, modifiers)
    }

    /// Alias for [`Runtime::dispatch_key`].
    pub fn send_key_event(&mut self, key: u32, text: &str, modifiers: u32) -> bool {
        self.engine_mut().send_key_event(key, text, modifiers)
    }

    /// Dispatch a headless key release event.
    pub fn dispatch_key_release(&mut self, key: u32, text: &str, modifiers: u32) -> bool {
        self.engine_mut().dispatch_key_release(key, text, modifiers)
    }
}
