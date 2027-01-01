// SPDX-License-Identifier: AGPL-3.0-only
//! Qt5Compat.GraphicalEffects / QtGraphicalEffects adapter metadata.
//!
//! Registers the effect items used by real shells with their Qt properties.
//! The scene bridge maps the supported subset onto kani-render offscreen
//! effects/masks and reports explicit diagnostics for unsupported advanced
//! effects instead of silently ignoring them.

use qml_runtime::Engine;
use qml_syntax::PropertyKind;

use crate::types::{add_prop, install_enum, item_visual_type, mutate_type};
use qml_runtime::QmlValue;

fn props(engine: &mut Engine, name: &str, entries: &[(&str, PropertyKind, QmlValue)]) {
    mutate_type(engine, name, |meta| {
        if meta.default_property.is_none() {
            meta.default_property = Some("data".into());
        }
        for (prop, kind, default) in entries {
            if meta.property(prop).is_none() {
                add_prop(meta, prop, *kind, default.clone(), false);
            }
        }
    });
}

fn effect_common(engine: &mut Engine, name: &str) {
    if engine.types().get(name).is_none() {
        item_visual_type(engine, name);
    }
    props(
        engine,
        name,
        &[
            ("source", PropertyKind::Var, QmlValue::Undefined),
            ("cached", PropertyKind::Bool, QmlValue::Bool(false)),
            ("cache", PropertyKind::Bool, QmlValue::Bool(false)),
            ("transparentBorder", PropertyKind::Bool, QmlValue::Bool(false)),
        ],
    );
}

fn real(default: f64) -> QmlValue {
    QmlValue::Number(default)
}

fn color(default: &str) -> QmlValue {
    QmlValue::String(default.into())
}

pub fn install_effect_types(engine: &mut Engine) {
    // Color effects.
    effect_common(engine, "ColorOverlay");
    props(engine, "ColorOverlay", &[
        ("color", PropertyKind::Color, color("#ff000000")),
    ]);
    effect_common(engine, "Colorize");
    props(engine, "Colorize", &[
        ("color", PropertyKind::Color, color("#ff000000")),
        ("hue", PropertyKind::Real, real(0.0)),
        ("saturation", PropertyKind::Real, real(0.0)),
        ("lightness", PropertyKind::Real, real(0.0)),
    ]);
    effect_common(engine, "Desaturate");
    props(engine, "Desaturate", &[
        ("desaturation", PropertyKind::Real, real(0.0)),
    ]);
    effect_common(engine, "Saturation");
    props(engine, "Saturation", &[
        ("saturation", PropertyKind::Real, real(1.0)),
        ("amount", PropertyKind::Real, real(1.0)),
    ]);
    effect_common(engine, "BrightnessContrast");
    props(engine, "BrightnessContrast", &[
        ("brightness", PropertyKind::Real, real(0.0)),
        ("contrast", PropertyKind::Real, real(0.0)),
    ]);
    effect_common(engine, "HueSaturation");
    props(engine, "HueSaturation", &[
        ("hue", PropertyKind::Real, real(0.0)),
        ("saturation", PropertyKind::Real, real(0.0)),
        ("lightness", PropertyKind::Real, real(0.0)),
    ]);
    effect_common(engine, "GammaAdjust");
    props(engine, "GammaAdjust", &[
        ("gamma", PropertyKind::Real, real(1.0)),
    ]);
    effect_common(engine, "Levels");
    props(engine, "Levels", &[
        ("minimumInput", PropertyKind::Real, real(0.0)),
        ("maximumInput", PropertyKind::Real, real(1.0)),
        ("minimumOutput", PropertyKind::Real, real(0.0)),
        ("maximumOutput", PropertyKind::Real, real(1.0)),
        ("sourceLevel", PropertyKind::Real, real(0.0)),
    ]);
    effect_common(engine, "Threshold");
    props(engine, "Threshold", &[
        ("maskSource", PropertyKind::Var, QmlValue::Undefined),
        ("threshold", PropertyKind::Real, real(0.0)),
        ("smoothness", PropertyKind::Real, real(0.0)),
    ]);

    // Blend / mask / displacement.
    effect_common(engine, "Blend");
    props(engine, "Blend", &[
        ("foregroundSource", PropertyKind::Var, QmlValue::Undefined),
        ("mode", PropertyKind::Int, real(0.0)),
    ]);
    effect_common(engine, "OpacityMask");
    props(engine, "OpacityMask", &[
        ("maskSource", PropertyKind::Var, QmlValue::Undefined),
        ("invert", PropertyKind::Bool, QmlValue::Bool(false)),
    ]);
    effect_common(engine, "DisplacementMap");
    props(engine, "DisplacementMap", &[
        ("displacementSource", PropertyKind::Var, QmlValue::Undefined),
        ("displacement", PropertyKind::Real, real(0.0)),
    ]);

    // Shadows / glows / blurs.
    effect_common(engine, "DropShadow");
    props(engine, "DropShadow", &[
        ("color", PropertyKind::Color, color("#ff000000")),
        ("radius", PropertyKind::Real, real(0.0)),
        ("samples", PropertyKind::Int, real(0.0)),
        ("spread", PropertyKind::Real, real(0.0)),
        ("horizontalOffset", PropertyKind::Real, real(0.0)),
        ("verticalOffset", PropertyKind::Real, real(0.0)),
    ]);
    effect_common(engine, "InnerShadow");
    props(engine, "InnerShadow", &[
        ("color", PropertyKind::Color, color("#ff000000")),
        ("radius", PropertyKind::Real, real(0.0)),
        ("samples", PropertyKind::Int, real(0.0)),
        ("spread", PropertyKind::Real, real(0.0)),
        ("horizontalOffset", PropertyKind::Real, real(0.0)),
        ("verticalOffset", PropertyKind::Real, real(0.0)),
    ]);
    effect_common(engine, "Glow");
    props(engine, "Glow", &[
        ("color", PropertyKind::Color, color("#ffffffff")),
        ("radius", PropertyKind::Real, real(0.0)),
        ("samples", PropertyKind::Int, real(0.0)),
        ("spread", PropertyKind::Real, real(0.0)),
    ]);
    effect_common(engine, "RectangularGlow");
    props(engine, "RectangularGlow", &[
        ("glowRadius", PropertyKind::Real, real(0.0)),
        ("spread", PropertyKind::Real, real(0.0)),
        ("color", PropertyKind::Color, color("#ffffffff")),
        ("cornerRadius", PropertyKind::Real, real(0.0)),
    ]);
    effect_common(engine, "GaussianBlur");
    props(engine, "GaussianBlur", &[
        ("radius", PropertyKind::Real, real(0.0)),
        ("samples", PropertyKind::Int, real(0.0)),
        ("deviation", PropertyKind::Real, real(0.0)),
    ]);
    effect_common(engine, "FastBlur");
    props(engine, "FastBlur", &[
        ("radius", PropertyKind::Real, real(0.0)),
    ]);
    effect_common(engine, "DirectionalBlur");
    props(engine, "DirectionalBlur", &[
        ("radius", PropertyKind::Real, real(0.0)),
        ("samples", PropertyKind::Int, real(0.0)),
        ("angle", PropertyKind::Real, real(0.0)),
        ("length", PropertyKind::Real, real(0.0)),
    ]);
    effect_common(engine, "ZoomBlur");
    props(engine, "ZoomBlur", &[
        ("length", PropertyKind::Real, real(0.0)),
        ("samples", PropertyKind::Int, real(0.0)),
        ("offset", PropertyKind::Var, qml_point(0.0, 0.0)),
    ]);
    effect_common(engine, "MaskedBlur");
    props(engine, "MaskedBlur", &[
        ("maskSource", PropertyKind::Var, QmlValue::Undefined),
        ("radius", PropertyKind::Real, real(0.0)),
        ("samples", PropertyKind::Int, real(0.0)),
    ]);
    effect_common(engine, "RadialBlur");
    props(engine, "RadialBlur", &[
        ("angle", PropertyKind::Real, real(0.0)),
        ("samples", PropertyKind::Int, real(0.0)),
    ]);

    // Gradients (GraphicalEffects flavor plus QtQuick gradient compatibility).
    for name in ["LinearGradient", "RadialGradient"] {
        if engine.types().get(name).is_none() {
            item_visual_type(engine, name);
        }
        props(engine, name, &[
            ("source", PropertyKind::Var, QmlValue::Undefined),
            ("cached", PropertyKind::Bool, QmlValue::Bool(false)),
            ("cache", PropertyKind::Bool, QmlValue::Bool(false)),
            ("gradient", PropertyKind::Var, QmlValue::Undefined),
            ("start", PropertyKind::Var, qml_point(0.0, 0.0)),
            ("end", PropertyKind::Var, qml_point(1.0, 0.0)),
            ("length", PropertyKind::Real, real(0.0)),
            ("horizontalOffset", PropertyKind::Real, real(0.0)),
            ("verticalOffset", PropertyKind::Real, real(0.0)),
            ("angle", PropertyKind::Real, real(0.0)),
            ("x1", PropertyKind::Real, real(0.0)),
            ("y1", PropertyKind::Real, real(0.0)),
            ("x2", PropertyKind::Real, real(0.0)),
            ("y2", PropertyKind::Real, real(0.0)),
            ("centerX", PropertyKind::Real, real(0.0)),
            ("centerY", PropertyKind::Real, real(0.0)),
            ("centerRadius", PropertyKind::Real, real(0.0)),
            ("focalX", PropertyKind::Real, real(0.0)),
            ("focalY", PropertyKind::Real, real(0.0)),
            ("focalRadius", PropertyKind::Real, real(0.0)),
        ]);
    }
    if engine.types().get("ConicalGradient").is_none() {
        item_visual_type(engine, "ConicalGradient");
    }
    props(engine, "ConicalGradient", &[
        ("gradient", PropertyKind::Var, QmlValue::Undefined),
        ("angle", PropertyKind::Real, real(0.0)),
        ("cached", PropertyKind::Bool, QmlValue::Bool(false)),
        ("cache", PropertyKind::Bool, QmlValue::Bool(false)),
        ("source", PropertyKind::Var, QmlValue::Undefined),
    ]);

    // Magnifier / perspective.
    effect_common(engine, "Magnifier");
    props(engine, "Magnifier", &[
        ("zoomFactor", PropertyKind::Real, real(1.0)),
        ("radius", PropertyKind::Real, real(0.0)),
    ]);
    effect_common(engine, "Perspective");
    props(engine, "Perspective", &[
        ("grid", PropertyKind::Bool, QmlValue::Bool(false)),
        ("homography", PropertyKind::Var, QmlValue::Undefined),
        ("matrix", PropertyKind::Var, QmlValue::Undefined),
    ]);

    // Blend mode enum plus legacy aliases.
    install_enum(engine, "Blend", &[
        ("Normal", 0.0),
        ("Add", 1.0),
        ("Multiply", 2.0),
        ("Screen", 3.0),
        ("Overlay", 4.0),
        ("Darken", 5.0),
        ("Lighten", 6.0),
        ("ColorDodge", 7.0),
        ("ColorBurn", 8.0),
        ("HardLight", 9.0),
        ("SoftLight", 10.0),
        ("Difference", 11.0),
        ("Exclusion", 12.0),
        ("Divide", 13.0),
        ("Subtract", 14.0),
    ]);
    install_enum(engine, "FastBlur", &[("TransparentBorder", 1.0)]);
    install_enum(engine, "GaussianBlur", &[("TransparentBorder", 1.0)]);
}

fn qml_point(x: f64, y: f64) -> QmlValue {
    let mut map = std::collections::BTreeMap::new();
    map.insert("x".into(), QmlValue::Number(x));
    map.insert("y".into(), QmlValue::Number(y));
    QmlValue::Map(map)
}
