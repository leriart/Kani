// SPDX-License-Identifier: AGPL-3.0-only
//! KDE Kirigami (`org.kde.kirigami`) and Plasma (`org.kde.plasma.*`)
//! adapters. Provides the type/property surface used by Kabuto, Neon and
//! Plasma shell QML, deterministic theme/unit singleton values and basic
//! configuration objects.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use qml_runtime::{Engine, ObjectId, QmlValue, MethodMeta, SignalMeta, TypeMetadata};
use qml_syntax::PropertyKind;

use crate::types::{add_prop, item_common, mutate_type};

fn ensure_prop(meta: &mut TypeMetadata, name: &str, kind: PropertyKind, default: QmlValue, readonly: bool) {
    if let Some(prop) = meta.properties.iter_mut().find(|p| p.name == name) {
        prop.kind = kind;
        prop.default = default;
        prop.readonly = readonly;
    } else {
        add_prop(meta, name, kind, default, readonly);
    }
}

fn ensure_signal(meta: &mut TypeMetadata, name: &str, params: &[&str]) {
    if !meta.signals.iter().any(|s| s.name == name) {
        meta.signals.push(SignalMeta {
            name: name.into(),
            params: params.iter().map(|p| (*p).to_string()).collect(),
        });
    }
}

fn ensure_method(meta: &mut TypeMetadata, name: &str, params: &[&str]) {
    if !meta.methods.iter().any(|m| m.name == name) {
        meta.methods.push(MethodMeta {
            name: name.into(),
            params: params.iter().map(|p| (*p).to_string()).collect(),
            description: String::new(),
        });
    }
}

fn visual_type(engine: &mut Engine, name: &str) {
    mutate_type(engine, name, |meta| {
        item_common(meta);
        if meta.default_property.is_none() {
            meta.default_property = Some("data".into());
        }
    });
}

fn map(entries: impl IntoIterator<Item = (&'static str, QmlValue)>) -> QmlValue {
    let mut out = BTreeMap::new();
    for (key, value) in entries {
        out.insert(key.to_string(), value);
    }
    QmlValue::Map(out)
}

fn s(value: &str) -> QmlValue {
    QmlValue::String(value.into())
}

fn n(value: f64) -> QmlValue {
    QmlValue::Number(value)
}

fn b(value: bool) -> QmlValue {
    QmlValue::Bool(value)
}

fn default_plasma_config() -> QmlValue {
    map([
        ("Path", s("")),
        ("FillMode", n(2.0)),
        ("Transparent", b(false)),
    ])
}

fn theme_map() -> QmlValue {
    map([
        ("backgroundColor", s("#eff0f1")),
        ("textColor", s("#232627")),
        ("disabledTextColor", s("#a0a0a0")),
        ("highlightColor", s("#3daee9")),
        ("highlightedTextColor", s("#ffffff")),
        ("activeTextColor", s("#2980b9")),
        ("linkColor", s("#2980b9")),
        ("visitedLinkColor", s("#7f8c8d")),
        ("negativeTextColor", s("#da4453")),
        ("neutralTextColor", s("#f67400")),
        ("positiveTextColor", s("#27ae60")),
        ("buttonBackgroundColor", s("#e8e8e8")),
        ("buttonTextColor", s("#232627")),
        ("viewBackgroundColor", s("#ffffff")),
        ("viewTextColor", s("#232627")),
        ("windowBackgroundColor", s("#eff0f1")),
        ("windowTextColor", s("#232627")),
        ("alternateBaseColor", s("#f5f5f5")),
        ("tooltipBackgroundColor", s("#f7f7f7")),
        ("tooltipTextColor", s("#232627")),
        ("shadowColor", s("#000000")),
        ("accentColor", s("#3daee9")),
        ("colorSet", n(0.0)),
        ("defaultFont", map([
            ("family", s("Noto Sans")),
            ("pointSize", n(10.0)),
            ("pixelSize", n(-1.0)),
            ("bold", b(false)),
            ("italic", b(false)),
            ("weight", n(400.0)),
        ])),
    ])
}

fn units_map() -> QmlValue {
    map([
        ("gridUnit", n(18.0)),
        ("devicePixelRatio", n(1.0)),
        ("smallSpacing", n(4.0)),
        ("largeSpacing", n(8.0)),
        ("hugeSpacing", n(20.0)),
        ("cornerRadius", n(5.0)),
        ("iconSizes", map([
            ("small", n(16.0)),
            ("smallMedium", n(22.0)),
            ("medium", n(32.0)),
            ("large", n(48.0)),
            ("huge", n(64.0)),
            ("enormous", n(128.0)),
        ])),
        ("fontMetrics", map([
            ("height", n(20.0)),
            ("ascent", n(15.0)),
            ("descent", n(5.0)),
            ("lineSpacing", n(22.0)),
        ])),
    ])
}

fn platform_map() -> QmlValue {
    map([
        ("isAndroid", b(false)),
        ("isIOS", b(false)),
        ("isMobile", b(false)),
        ("isDesktop", b(true)),
        ("isLinux", b(true)),
        ("isWindows", b(false)),
        ("isMacOS", b(false)),
        ("isOSX", b(false)),
        ("hasTouchscreen", b(false)),
        ("shortcutModifier", s("Ctrl")),
        ("themeName", s("default")),
        ("style", s("org.kde.desktop")),
        ("formFactor", s("desktop")),
        ("enabled", b(true)),
        ("defaultFont", map([
            ("family", s("Noto Sans")),
            ("pointSize", n(10.0)),
            ("pixelSize", n(-1.0)),
        ])),
    ])
}

fn settings_singleton_map() -> QmlValue {
    map([
        ("isMobile", b(false)),
        ("tabletMode", b(false)),
        ("theme", s("org.kde.breeze.desktop")),
        ("colorScheme", n(0.0)),
        ("isHighContrast", b(false)),
        ("reducedMotion", b(false)),
        ("animationDurationFactor", n(1.0)),
        ("hasTransparency", b(true)),
        ("hasBlur", b(true)),
        ("isWindows", b(false)),
        ("isLinux", b(true)),
    ])
}

fn color_scheme_map() -> QmlValue {
    map([
        ("BreezeLight", n(0.0)),
        ("BreezeDark", n(1.0)),
        ("Windows", n(2.0)),
        ("Fusion", n(3.0)),
        ("Generic", n(4.0)),
    ])
}

fn install_globals(engine: &mut Engine) {
    let kirigami = map([
        ("Theme", theme_map()),
        ("Units", units_map()),
        ("Platform", platform_map()),
        ("Settings", settings_singleton_map()),
        ("ColorScheme", color_scheme_map()),
        ("FormFactor", map([("Unknown", n(0.0)), ("Desktop", n(1.0)), ("Mobile", n(2.0)), ("Planar", n(3.0))])),
    ]);
    engine.install_global_value("Kirigami", kirigami.clone());
    engine.install_global_value("Units", units_map());
    engine.install_global_value("Platform", platform_map());
    let plasma_core = map([
        ("Theme", theme_map()),
        ("Units", units_map()),
        ("Platform", platform_map()),
        ("Settings", settings_singleton_map()),
    ]);
    engine.install_global_value("PlasmaCore", plasma_core.clone());
    engine.install_global_value("Plasma", plasma_core);
    let _ = kirigami;
}

pub fn install_kirigami_types(engine: &mut Engine) {
    install_globals(engine);

    // Extend window/page controls with Kirigami/Plasma properties.
    for name in ["ApplicationWindow", "AbstractApplicationWindow"] {
        mutate_type(engine, name, |meta| {
            for (prop, kind, value) in [
                ("wideScreen", PropertyKind::Bool, b(false)),
                ("globalDrawer", PropertyKind::Var, QmlValue::Undefined),
                ("contextDrawer", PropertyKind::Var, QmlValue::Undefined),
                ("pageStack", PropertyKind::Var, QmlValue::Undefined),
                ("overlay", PropertyKind::Var, QmlValue::Undefined),
                ("window", PropertyKind::Var, QmlValue::Undefined),
            ] {
                ensure_prop(meta, prop, kind, value, false);
            }
        });
    }
    mutate_type(engine, "Page", |meta| {
        for (prop, kind, value) in [
            ("title", PropertyKind::String, s("")),
            ("actions", PropertyKind::Var, QmlValue::Undefined),
            ("header", PropertyKind::Var, QmlValue::Undefined),
            ("footer", PropertyKind::Var, QmlValue::Undefined),
            ("globalToolBar", PropertyKind::Var, QmlValue::Undefined),
            ("flickable", PropertyKind::Var, QmlValue::Undefined),
            ("isPaused", PropertyKind::Bool, b(false)),
            ("supportsRefreshing", PropertyKind::Bool, b(false)),
            ("refreshing", PropertyKind::Bool, b(false)),
            ("contentItem", PropertyKind::Var, QmlValue::Undefined),
            ("background", PropertyKind::Var, QmlValue::Undefined),
            ("padding", PropertyKind::Real, n(0.0)),
        ] {
            ensure_prop(meta, prop, kind, value, false);
        }
    });

    // ApplicationHeader / GlobalDrawer / OverlaySheet / SwipeListItem.
    visual_type(engine, "ApplicationHeader");
    mutate_type(engine, "ApplicationHeader", |meta| {
        for (prop, kind, value) in [
            ("title", PropertyKind::String, s("")),
            ("subtitle", PropertyKind::String, s("")),
            ("leftActions", PropertyKind::List, QmlValue::Array(Vec::new())),
            ("rightActions", PropertyKind::List, QmlValue::Array(Vec::new())),
            ("toolBar", PropertyKind::Var, QmlValue::Undefined),
            ("background", PropertyKind::Var, QmlValue::Undefined),
            ("contentItem", PropertyKind::Var, QmlValue::Undefined),
            ("height", PropertyKind::Real, n(48.0)),
            ("implicitHeight", PropertyKind::Real, n(48.0)),
        ] {
            ensure_prop(meta, prop, kind, value, false);
        }
    });
    visual_type(engine, "GlobalDrawer");
    mutate_type(engine, "GlobalDrawer", |meta| {
        for (prop, kind, value) in [
            ("open", PropertyKind::Bool, b(false)),
            ("opened", PropertyKind::Bool, b(false)),
            ("visible", PropertyKind::Bool, b(false)),
            ("enabled", PropertyKind::Bool, b(true)),
            ("modal", PropertyKind::Bool, b(true)),
            ("title", PropertyKind::String, s("")),
            ("subtitle", PropertyKind::String, s("")),
            ("header", PropertyKind::Var, QmlValue::Undefined),
            ("footer", PropertyKind::Var, QmlValue::Undefined),
            ("actions", PropertyKind::List, QmlValue::Array(Vec::new())),
            ("contentItem", PropertyKind::Var, QmlValue::Undefined),
            ("background", PropertyKind::Var, QmlValue::Undefined),
            ("width", PropertyKind::Real, n(280.0)),
            ("height", PropertyKind::Real, n(0.0)),
            ("edge", PropertyKind::Int, n(0.0)),
        ] {
            ensure_prop(meta, prop, kind, value, false);
        }
        for signal in ["opened", "closed", "openedChanged", "closedChanged"] {
            ensure_signal(meta, signal, &[]);
        }
        for method in ["open", "close"] {
            ensure_method(meta, method, &[]);
        }
    });
    visual_type(engine, "OverlaySheet");
    mutate_type(engine, "OverlaySheet", |meta| {
        for (prop, kind, value) in [
            ("open", PropertyKind::Bool, b(false)),
            ("visible", PropertyKind::Bool, b(false)),
            ("modal", PropertyKind::Bool, b(true)),
            ("title", PropertyKind::String, s("")),
            ("header", PropertyKind::Var, QmlValue::Undefined),
            ("footer", PropertyKind::Var, QmlValue::Undefined),
            ("contentItem", PropertyKind::Var, QmlValue::Undefined),
            ("background", PropertyKind::Var, QmlValue::Undefined),
            ("parent", PropertyKind::Var, QmlValue::Undefined),
            ("sheetOpen", PropertyKind::Bool, b(false)),
        ] {
            ensure_prop(meta, prop, kind, value, false);
        }
        for signal in ["opened", "closed", "openedChanged", "closedChanged"] {
            ensure_signal(meta, signal, &[]);
        }
        for method in ["open", "close"] {
            ensure_method(meta, method, &[]);
        }
    });
    visual_type(engine, "SwipeListItem");
    mutate_type(engine, "SwipeListItem", |meta| {
        for (prop, kind, value) in [
            ("text", PropertyKind::String, s("")),
            ("icon", PropertyKind::Var, QmlValue::Undefined),
            ("actions", PropertyKind::Var, QmlValue::Undefined),
            ("leadingActions", PropertyKind::Var, QmlValue::Undefined),
            ("trailingActions", PropertyKind::Var, QmlValue::Undefined),
            ("background", PropertyKind::Var, QmlValue::Undefined),
            ("contentItem", PropertyKind::Var, QmlValue::Undefined),
            ("supportsSwipe", PropertyKind::Bool, b(true)),
            ("swipeEnabled", PropertyKind::Bool, b(true)),
            ("swipe", PropertyKind::Var, QmlValue::Undefined),
            ("highlighted", PropertyKind::Bool, b(false)),
            ("pressed", PropertyKind::Bool, b(false)),
            ("checked", PropertyKind::Bool, b(false)),
            ("checkable", PropertyKind::Bool, b(false)),
        ] {
            ensure_prop(meta, prop, kind, value, false);
        }
        for signal in ["clicked", "pressed", "released", "toggled", "checkedChanged"] {
            ensure_signal(meta, signal, &[]);
        }
        ensure_method(meta, "click", &[]);
    });

    // Common Kirigami visual helpers.
    for (name, w, h) in [
        ("Heading", 0.0, 0.0),
        ("Title", 0.0, 0.0),
        ("Subtitle", 0.0, 0.0),
        ("Separator", 0.0, 1.0),
        ("ItemSeparator", 0.0, 1.0),
        ("AbstractCard", 0.0, 0.0),
        ("Card", 0.0, 0.0),
        ("BasicListItem", 0.0, 36.0),
        ("AbstractListItem", 0.0, 36.0),
        ("InlineMessage", 0.0, 0.0),
        ("PlaceholderMessage", 0.0, 0.0),
        ("OverlayDrawer", 0.0, 0.0),
        ("NavigationTabBar", 0.0, 48.0),
        ("ActionToolBar", 0.0, 48.0),
        ("PromptDialog", 0.0, 0.0),
        ("Toast", 0.0, 0.0),
        ("PasswordField", 160.0, 32.0),
        ("Icon", 16.0, 16.0),
        ("IconItem", 16.0, 16.0),
        ("FrameSvgItem", 0.0, 0.0),
        ("Svg", 0.0, 0.0),
        ("SvgItem", 0.0, 0.0),
        ("DataSource", 0.0, 0.0),
        ("WindowThumbnail", 0.0, 0.0),
    ] {
        visual_type(engine, name);
        if w > 0.0 || h > 0.0 {
            mutate_type(engine, name, |meta| {
                if w > 0.0 {
                    ensure_prop(meta, "implicitWidth", PropertyKind::Real, n(w), false);
                }
                if h > 0.0 {
                    ensure_prop(meta, "implicitHeight", PropertyKind::Real, n(h), false);
                }
            });
        }
    }
    for name in ["Heading", "Title", "Subtitle"] {
        mutate_type(engine, name, |meta| {
            for (prop, kind, value) in [
                ("text", PropertyKind::String, s("")),
                ("level", PropertyKind::Int, n(1.0)),
                ("color", PropertyKind::Color, s("#232627")),
                ("font", PropertyKind::Var, QmlValue::Undefined),
                ("elide", PropertyKind::Int, n(0.0)),
                ("wrapMode", PropertyKind::Int, n(0.0)),
                ("horizontalAlignment", PropertyKind::Int, n(0.0)),
            ] {
                ensure_prop(meta, prop, kind, value, false);
            }
        });
    }
    for name in ["AbstractCard", "Card"] {
        mutate_type(engine, name, |meta| {
            for (prop, kind, value) in [
                ("header", PropertyKind::Var, QmlValue::Undefined),
                ("footer", PropertyKind::Var, QmlValue::Undefined),
                ("contentItem", PropertyKind::Var, QmlValue::Undefined),
                ("background", PropertyKind::Var, QmlValue::Undefined),
            ] {
                ensure_prop(meta, prop, kind, value, false);
            }
        });
    }
    for name in ["BasicListItem", "AbstractListItem"] {
        mutate_type(engine, name, |meta| {
            for (prop, kind, value) in [
                ("text", PropertyKind::String, s("")),
                ("icon", PropertyKind::Var, QmlValue::Undefined),
                ("actions", PropertyKind::Var, QmlValue::Undefined),
                ("leadingActions", PropertyKind::Var, QmlValue::Undefined),
                ("trailingActions", PropertyKind::Var, QmlValue::Undefined),
                ("background", PropertyKind::Var, QmlValue::Undefined),
                ("contentItem", PropertyKind::Var, QmlValue::Undefined),
                ("checked", PropertyKind::Bool, b(false)),
                ("checkable", PropertyKind::Bool, b(false)),
                ("highlighted", PropertyKind::Bool, b(false)),
            ] {
                ensure_prop(meta, prop, kind, value, false);
            }
            for signal in ["clicked", "pressed", "released", "toggled"] {
                ensure_signal(meta, signal, &[]);
            }
            ensure_method(meta, "click", &[]);
        });
    }
    for name in ["OverlayDrawer", "NavigationTabBar", "ActionToolBar", "PromptDialog"] {
        mutate_type(engine, name, |meta| {
            for (prop, kind, value) in [
                ("open", PropertyKind::Bool, b(false)),
                ("visible", PropertyKind::Bool, b(false)),
                ("opened", PropertyKind::Bool, b(false)),
                ("modal", PropertyKind::Bool, b(false)),
                ("title", PropertyKind::String, s("")),
                ("text", PropertyKind::String, s("")),
                ("actions", PropertyKind::Var, QmlValue::Undefined),
                ("contentItem", PropertyKind::Var, QmlValue::Undefined),
                ("background", PropertyKind::Var, QmlValue::Undefined),
            ] {
                ensure_prop(meta, prop, kind, value, false);
            }
            for signal in ["opened", "closed", "accepted", "rejected", "clicked"] {
                ensure_signal(meta, signal, &[]);
            }
            for method in ["open", "close", "accept", "reject"] {
                ensure_method(meta, method, &[]);
            }
        });
    }
    for name in ["PlaceholderMessage", "InlineMessage"] {
        mutate_type(engine, name, |meta| {
            for (prop, kind, value) in [
                ("text", PropertyKind::String, s("")),
                ("messageType", PropertyKind::Int, n(0.0)),
                ("icon", PropertyKind::Var, QmlValue::Undefined),
            ] {
                ensure_prop(meta, prop, kind, value, false);
            }
        });
    }
    for name in ["Icon", "IconItem", "IconItem"] {
        mutate_type(engine, name, |meta| {
            for (prop, kind, value) in [
                ("name", PropertyKind::String, s("")),
                ("source", PropertyKind::String, s("")),
                ("color", PropertyKind::Color, s("#232627")),
                ("implicitWidth", PropertyKind::Real, n(16.0)),
                ("implicitHeight", PropertyKind::Real, n(16.0)),
                ("valid", PropertyKind::Bool, b(true)),
                ("smooth", PropertyKind::Bool, b(true)),
            ] {
                ensure_prop(meta, prop, kind, value, false);
            }
        });
    }
    for name in ["FrameSvgItem", "Svg", "SvgItem", "DataSource", "WindowThumbnail"] {
        mutate_type(engine, name, |meta| {
            for (prop, kind, value) in [
                ("source", PropertyKind::String, s("")),
                ("imagePath", PropertyKind::String, s("")),
                ("prefix", PropertyKind::String, s("")),
                ("elementId", PropertyKind::String, s("")),
                ("enabledBorders", PropertyKind::Int, n(0.0)),
                ("imageSet", PropertyKind::String, s("")),
                ("window", PropertyKind::Var, QmlValue::Undefined),
                ("data", PropertyKind::Var, QmlValue::Undefined),
            ] {
                ensure_prop(meta, prop, kind, value, false);
            }
        });
    }
    for name in ["Separator", "ItemSeparator"] {
        mutate_type(engine, name, |meta| {
            ensure_prop(meta, "color", PropertyKind::Color, s("#c8c8c8"), false);
        });
    }
    for name in ["PasswordField", "Toast"] {
        mutate_type(engine, name, |meta| {
            for (prop, kind, value) in [
                ("text", PropertyKind::String, s("")),
                ("placeholderText", PropertyKind::String, s("")),
                ("echoMode", PropertyKind::Int, n(1.0)),
                ("message", PropertyKind::String, s("")),
                ("timeout", PropertyKind::Int, n(2000.0)),
                ("showCloseButton", PropertyKind::Bool, b(false)),
            ] {
                ensure_prop(meta, prop, kind, value, false);
            }
        });
    }

    // Settings / Config objects.
    for name in ["Settings", "Config"] {
        mutate_type(engine, name, |meta| {
            if meta.default_property.is_none() {
                meta.default_property = Some("data".into());
            }
            for (prop, kind, value) in [
                ("fileName", PropertyKind::String, s("")),
                ("file", PropertyKind::String, s("")),
                ("group", PropertyKind::String, s("")),
                ("category", PropertyKind::String, s("")),
                ("readOnly", PropertyKind::Bool, b(false)),
                ("loaded", PropertyKind::Bool, b(true)),
                ("persistent", PropertyKind::Bool, b(true)),
                ("source", PropertyKind::String, s("")),
                ("values", PropertyKind::Var, QmlValue::Map(BTreeMap::new())),
            ] {
                ensure_prop(meta, prop, kind, value, false);
            }
            for signal in ["changed", "saved", "loadedChanged", "savedChanged"] {
                ensure_signal(meta, signal, &[]);
            }
            for method in ["sync", "save", "load", "read", "write", "reset"] {
                ensure_method(meta, method, &[]);
            }
            for (method, params) in [("value", vec!["key", "defaultValue"]), ("setValue", vec!["key", "value"])] {
                ensure_method(meta, method, &params);
            }
        });
    }

    // Plasma types.
    for name in ["WallpaperItem", "PlasmoidItem", "ContainmentItem", "AppletInterface"] {
        visual_type(engine, name);
        mutate_type(engine, name, |meta| {
            for (prop, kind, value) in [
                ("configuration", PropertyKind::Var, default_plasma_config()),
                ("config", PropertyKind::Var, default_plasma_config()),
                ("plasmoid", PropertyKind::Var, QmlValue::Undefined),
                ("compactRepresentation", PropertyKind::Var, QmlValue::Undefined),
                ("fullRepresentation", PropertyKind::Var, QmlValue::Undefined),
                ("preferredRepresentation", PropertyKind::Int, n(0.0)),
                ("expanded", PropertyKind::Bool, b(false)),
                ("hideOnWindowDeactivate", PropertyKind::Bool, b(true)),
                ("activationTogglesExpanded", PropertyKind::Bool, b(true)),
                ("switchWidth", PropertyKind::Real, n(0.0)),
                ("switchHeight", PropertyKind::Real, n(0.0)),
                ("status", PropertyKind::Int, n(0.0)),
                ("busy", PropertyKind::Bool, b(false)),
                ("title", PropertyKind::String, s("")),
                ("icon", PropertyKind::String, s("")),
                ("formFactor", PropertyKind::Int, n(1.0)),
                ("location", PropertyKind::Int, n(0.0)),
                ("currentApplet", PropertyKind::Var, QmlValue::Undefined),
            ] {
                ensure_prop(meta, prop, kind, value, false);
            }
            for signal in ["configurationChanged", "expandedChanged", "statusChanged"] {
                ensure_signal(meta, signal, &[]);
            }
            ensure_method(meta, "reloadConfig", &[]);
        });
    }
    for name in ["ConfigModel", "ConfigPropertyMap"] {
        mutate_type(engine, name, |meta| {
            for (prop, kind, value) in [
                ("values", PropertyKind::Var, QmlValue::Map(BTreeMap::new())),
                ("model", PropertyKind::Var, QmlValue::Array(Vec::new())),
                ("count", PropertyKind::Int, n(0.0)),
            ] {
                ensure_prop(meta, prop, kind, value, false);
            }
            for method in ["reload", "save"] {
                ensure_method(meta, method, &[]);
            }
        });
    }

    // Enums. (Kirigami is the singleton map installed above; merge constants
    // into Plasmoid's singleton object properties instead of overwriting it.)
    let plasmoid_constants = &[
        ("Unknown", 0.0),
        ("Passive", 1.0),
        ("Active", 2.0),
        ("NeedsAttention", 3.0),
        ("AcceptingInput", 4.0),
        ("Hidden", 5.0),
        ("Horizontal", 2.0),
        ("Vertical", 1.0),
        ("TopEdge", 1.0),
        ("BottomEdge", 4.0),
        ("LeftEdge", 2.0),
        ("RightEdge", 8.0),
    ];

    // Plasmoid singleton object used by Plasma applets/wallpapers.
    let mut meta = TypeMetadata::new("Plasmoid");
    for (prop, kind, value) in [
        ("configuration", PropertyKind::Var, default_plasma_config()),
        ("config", PropertyKind::Var, default_plasma_config()),
        ("status", PropertyKind::Int, n(0.0)),
        ("busy", PropertyKind::Bool, b(false)),
        ("expanded", PropertyKind::Bool, b(false)),
        ("title", PropertyKind::String, s("")),
        ("icon", PropertyKind::String, s("")),
        ("formFactor", PropertyKind::Int, n(2.0)),
        ("location", PropertyKind::Int, n(0.0)),
        ("containment", PropertyKind::Var, QmlValue::Undefined),
        ("compactRepresentation", PropertyKind::Var, QmlValue::Undefined),
        ("fullRepresentation", PropertyKind::Var, QmlValue::Undefined),
        ("preferredRepresentation", PropertyKind::Int, n(0.0)),
    ] {
        ensure_prop(&mut meta, prop, kind, value, false);
    }
    for (name, value) in plasmoid_constants {
        ensure_prop(&mut meta, name, PropertyKind::Int, n(*value), true);
    }
    ensure_signal(&mut meta, "configurationChanged", &[]);
    ensure_signal(&mut meta, "statusChanged", &[]);
    ensure_method(&mut meta, "reloadConfig", &[]);
    ensure_method(&mut meta, "setBusy", &["busy"]);
    engine.register_type(meta);
    let plasmoid = engine.create_object("Plasmoid", None);
    let mut config = BTreeMap::new();
    config.insert("Path".into(), s(""));
    config.insert("FillMode".into(), n(2.0));
    config.insert("Transparent".into(), b(false));
    let _ = engine.set_property(plasmoid, "configuration", QmlValue::Map(config.clone()));
    let _ = engine.set_property(plasmoid, "config", QmlValue::Map(config));
    for (name, value) in plasmoid_constants {
        let _ = engine.set_property(plasmoid, *name, QmlValue::Number(*value));
    }
    engine.register_native_method(plasmoid, "reloadConfig", |engine, object, _args| {
        let _ = engine.emit_signal_now(object, "configurationChanged", Vec::new());
        Ok(QmlValue::Undefined)
    });
    engine.register_native_method(plasmoid, "setBusy", |engine, object, args| {
        let busy = args.first().map(|v| v.is_truthy()).unwrap_or(false);
        let _ = engine.set_property(object, "busy", QmlValue::Bool(busy));
        Ok(QmlValue::Undefined)
    });
    engine.install_singleton("Plasmoid", plasmoid);
}

pub fn install_kirigami(engine: &mut Engine) {
    install_kirigami_types(engine);
    install_kirigami_hooks(engine);
}

fn install_kirigami_hooks(engine: &mut Engine) {
    for type_name in ["GlobalDrawer", "OverlaySheet", "OverlayDrawer", "PromptDialog"] {
        engine.register_native_factory(type_name, move |engine, object| {
            let state = Rc::new(RefCell::new(false));
            let open_fn = {
                let state = state.clone();
                move |engine: &mut Engine, object: ObjectId, open: bool| {
                    let was = *state.borrow();
                    *state.borrow_mut() = open;
                    let _ = engine.set_property(object, "open", QmlValue::Bool(open));
                    let _ = engine.set_property(object, "visible", QmlValue::Bool(open));
                    let _ = engine.set_property(object, "opened", QmlValue::Bool(open));
                    let _ = engine.set_property(object, "sheetOpen", QmlValue::Bool(open));
                    if open && !was {
                        let _ = engine.emit_signal_now(object, "opened", Vec::new());
                    } else if !open && was {
                        let _ = engine.emit_signal_now(object, "closed", Vec::new());
                    }
                }
            };
            {
                let open_fn = open_fn.clone();
                engine.register_native_method(object, "open", move |engine, object, _args| {
                    open_fn(engine, object, true);
                    Ok(QmlValue::Undefined)
                });
            }
            {
                let open_fn = open_fn.clone();
                engine.register_native_method(object, "close", move |engine, object, _args| {
                    open_fn(engine, object, false);
                    Ok(QmlValue::Undefined)
                });
            }
            engine.register_native_method(object, "accept", |engine, object, _args| {
                let _ = engine.emit_signal_now(object, "accepted", Vec::new());
                let _ = engine.set_property(object, "open", QmlValue::Bool(false));
                let _ = engine.set_property(object, "visible", QmlValue::Bool(false));
                Ok(QmlValue::Undefined)
            });
            engine.register_native_method(object, "reject", |engine, object, _args| {
                let _ = engine.emit_signal_now(object, "rejected", Vec::new());
                let _ = engine.set_property(object, "open", QmlValue::Bool(false));
                let _ = engine.set_property(object, "visible", QmlValue::Bool(false));
                Ok(QmlValue::Undefined)
            });
        });
    }
    for type_name in ["WallpaperItem", "PlasmoidItem", "ContainmentItem", "AppletInterface"] {
        engine.register_native_factory(type_name, move |engine, object| {
            let mut config = BTreeMap::new();
            config.insert("Path".into(), s(""));
            config.insert("FillMode".into(), n(2.0));
            config.insert("Transparent".into(), b(false));
            if matches!(engine.get_property(object, "configuration"), Ok(QmlValue::Map(m)) if m.is_empty()) {
                let _ = engine.set_property(object, "configuration", QmlValue::Map(config.clone()));
            }
            if matches!(engine.get_property(object, "config"), Ok(QmlValue::Map(m)) if m.is_empty()) {
                let _ = engine.set_property(object, "config", QmlValue::Map(config));
            }
            engine.register_native_method(object, "reloadConfig", |engine, object, _args| {
                let _ = engine.emit_signal_now(object, "configurationChanged", Vec::new());
                Ok(QmlValue::Undefined)
            });
        });
    }
    for type_name in ["Separator", "ItemSeparator"] {
        engine.register_native_factory(type_name, |_engine, _object| {});
    }
    for type_name in ["SwipeListItem", "BasicListItem", "AbstractListItem"] {
        engine.register_native_factory(type_name, move |engine, object| {
            engine.register_native_method(object, "click", |engine, object, _args| {
                if get_bool(engine, object, "checkable") {
                    let next = !get_bool(engine, object, "checked");
                    let _ = engine.set_property(object, "checked", QmlValue::Bool(next));
                    let _ = engine.emit_signal_now(object, "toggled", Vec::new());
                }
                let _ = engine.emit_signal_now(object, "clicked", Vec::new());
                Ok(QmlValue::Undefined)
            });
        });
    }
    for type_name in ["Settings", "Config"] {
        engine.register_native_factory(type_name, move |engine, object| {
            engine.register_native_method(object, "sync", |engine, object, _args| {
                let _ = engine.emit_signal_now(object, "saved", Vec::new());
                Ok(QmlValue::Undefined)
            });
            engine.register_native_method(object, "save", |engine, object, _args| {
                let _ = engine.emit_signal_now(object, "saved", Vec::new());
                Ok(QmlValue::Undefined)
            });
            engine.register_native_method(object, "load", |engine, object, _args| {
                let _ = engine.emit_signal_now(object, "loadedChanged", Vec::new());
                Ok(QmlValue::Undefined)
            });
            engine.register_native_method(object, "read", |_e, _o, _a| Ok(QmlValue::Undefined));
            engine.register_native_method(object, "write", |_e, _o, _a| Ok(QmlValue::Undefined));
            engine.register_native_method(object, "reset", |engine, object, _args| {
                let _ = engine.emit_signal_now(object, "changed", Vec::new());
                Ok(QmlValue::Undefined)
            });
            engine.register_native_method(object, "value", |engine, object, args| {
                let key = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                let default = args.get(1).cloned().unwrap_or(QmlValue::Undefined);
                if let Ok(QmlValue::Map(values)) = engine.get_property(object, "values") {
                    if let Some(value) = values.get(&key) {
                        return Ok(value.clone());
                    }
                }
                if let Ok(value) = engine.get_property(object, &key) {
                    return Ok(value);
                }
                Ok(default)
            });
            engine.register_native_method(object, "setValue", |engine, object, args| {
                let key = args.first().map(|v| v.to_js_string()).unwrap_or_default();
                let value = args.get(1).cloned().unwrap_or(QmlValue::Undefined);
                let mut values = match engine.get_property(object, "values") {
                    Ok(QmlValue::Map(map)) => map,
                    _ => BTreeMap::new(),
                };
                values.insert(key, value);
                let _ = engine.set_property(object, "values", QmlValue::Map(values));
                let _ = engine.emit_signal_now(object, "changed", Vec::new());
                Ok(QmlValue::Undefined)
            });
        });
    }
}

fn get_bool(engine: &Engine, object: ObjectId, name: &str) -> bool {
    engine
        .get_property(object, name)
        .ok()
        .map(|v| v.is_truthy())
        .unwrap_or(false)
}
