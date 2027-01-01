// SPDX-License-Identifier: AGPL-3.0-only
//! Headless QtQuick.Controls adapter.
//!
//! Implements the basic Controls surface used by real shells: windows, the
//! Control/AbstractButton hierarchy, text fields, sliders, progress bars,
//! menus, popups/dialogs, combo boxes, tab bars, stack views, page/container
//! types and their enums. Properties, signals and methods have deterministic
//! headless behaviour (press/click/toggle, value clamping/stepping, open/close
//! and accept/reject) without a display server.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use qml_runtime::{Engine, ObjectId, QmlValue, MethodMeta, SignalMeta};
use qml_syntax::PropertyKind;

use crate::types::{add_prop, default_font_map, install_enum, item_common, mutate_type};

fn ensure_prop(meta: &mut qml_runtime::TypeMetadata, name: &str, kind: PropertyKind, default: QmlValue) {
    if meta.property(name).is_none() {
        add_prop(meta, name, kind, default, false);
    }
}

fn set_prop(meta: &mut qml_runtime::TypeMetadata, name: &str, kind: PropertyKind, default: QmlValue, readonly: bool) {
    add_prop(meta, name, kind, default, readonly);
}

fn ensure_signal(meta: &mut qml_runtime::TypeMetadata, name: &str, params: &[&str]) {
    if !meta.signals.iter().any(|s| s.name == name) {
        meta.signals.push(SignalMeta {
            name: name.into(),
            params: params.iter().map(|p| (*p).to_string()).collect(),
        });
    }
}

fn ensure_method(meta: &mut qml_runtime::TypeMetadata, name: &str, params: &[&str]) {
    if !meta.methods.iter().any(|m| m.name == name) {
        meta.methods.push(MethodMeta {
            name: name.into(),
            params: params.iter().map(|p| (*p).to_string()).collect(),
            description: String::new(),
        });
    }
}

fn num(value: Option<&QmlValue>, default: f64) -> f64 {
    match value {
        Some(QmlValue::Number(n)) if n.is_finite() => *n,
        Some(QmlValue::Bool(b)) => {
            if *b { 1.0 } else { 0.0 }
        }
        Some(QmlValue::String(s)) => s.trim().parse().unwrap_or(default),
        _ => default,
    }
}

fn boolean(value: Option<&QmlValue>, default: bool) -> bool {
    match value {
        Some(QmlValue::Bool(b)) => *b,
        Some(QmlValue::Number(n)) => *n != 0.0,
        Some(QmlValue::String(s)) => !s.is_empty() && s != "false" && s != "0",
        _ => default,
    }
}

fn string(value: Option<&QmlValue>) -> String {
    value.map(QmlValue::to_js_string).unwrap_or_default()
}

fn get_num(engine: &Engine, object: ObjectId, name: &str, default: f64) -> f64 {
    engine
        .get_property(object, name)
        .ok()
        .map(|v| num(Some(&v), default))
        .unwrap_or(default)
}

fn get_bool(engine: &Engine, object: ObjectId, name: &str, default: bool) -> bool {
    engine
        .get_property(object, name)
        .ok()
        .map(|v| boolean(Some(&v), default))
        .unwrap_or(default)
}

fn get_string(engine: &Engine, object: ObjectId, name: &str) -> String {
    engine
        .get_property(object, name)
        .ok()
        .map(|v| string(Some(&v)))
        .unwrap_or_default()
}

fn set_if_changed(engine: &mut Engine, object: ObjectId, name: &str, value: QmlValue) {
    let current = engine.get_property(object, name).ok();
    if current.as_ref() != Some(&value) {
        let _ = engine.set_property(object, name, value);
    }
}

fn icon_map() -> QmlValue {
    QmlValue::Map(BTreeMap::from([
        ("name".into(), QmlValue::String(String::new())),
        ("source".into(), QmlValue::String(String::new())),
        ("color".into(), QmlValue::String("#00000000".into())),
        ("width".into(), QmlValue::Number(0.0)),
        ("height".into(), QmlValue::Number(0.0)),
        ("cache".into(), QmlValue::Bool(true)),
        ("mask".into(), QmlValue::Bool(false)),
    ]))
}

fn emit(engine: &mut Engine, object: ObjectId, signal: &str, args: Vec<QmlValue>) {
    let _ = engine.emit_signal(object, signal, args);
}

fn emit_now(engine: &mut Engine, object: ObjectId, signal: &str, args: Vec<QmlValue>) {
    let _ = engine.emit_signal_now(object, signal, args);
}

fn has_prop(engine: &Engine, object: ObjectId, name: &str) -> bool {
    engine.object(object).is_some_and(|obj| obj.has_property(name))
}

// ---------------------------------------------------------------------------
// Metadata
// ---------------------------------------------------------------------------

fn control_base(engine: &mut Engine, name: &str, implicit_width: f64, implicit_height: f64) {
    mutate_type(engine, name, |meta| {
        item_common(meta);
        if meta.default_property.is_none() {
            meta.default_property = Some("data".into());
        }
        for (prop, kind, value) in [
            ("background", PropertyKind::Var, QmlValue::Undefined),
            ("contentItem", PropertyKind::Var, QmlValue::Undefined),
            ("contentData", PropertyKind::List, QmlValue::Array(Vec::new())),
            ("contentChildren", PropertyKind::List, QmlValue::Array(Vec::new())),
            ("implicitContentWidth", PropertyKind::Real, QmlValue::Number(0.0)),
            ("implicitContentHeight", PropertyKind::Real, QmlValue::Number(0.0)),
            ("implicitBackgroundWidth", PropertyKind::Real, QmlValue::Number(0.0)),
            ("implicitBackgroundHeight", PropertyKind::Real, QmlValue::Number(0.0)),
            ("padding", PropertyKind::Real, QmlValue::Number(0.0)),
            ("leftPadding", PropertyKind::Real, QmlValue::Number(0.0)),
            ("rightPadding", PropertyKind::Real, QmlValue::Number(0.0)),
            ("topPadding", PropertyKind::Real, QmlValue::Number(0.0)),
            ("bottomPadding", PropertyKind::Real, QmlValue::Number(0.0)),
            ("horizontalPadding", PropertyKind::Real, QmlValue::Number(0.0)),
            ("verticalPadding", PropertyKind::Real, QmlValue::Number(0.0)),
            ("topInset", PropertyKind::Real, QmlValue::Number(0.0)),
            ("leftInset", PropertyKind::Real, QmlValue::Number(0.0)),
            ("rightInset", PropertyKind::Real, QmlValue::Number(0.0)),
            ("bottomInset", PropertyKind::Real, QmlValue::Number(0.0)),
            ("availableWidth", PropertyKind::Real, QmlValue::Number(0.0)),
            ("availableHeight", PropertyKind::Real, QmlValue::Number(0.0)),
            ("font", PropertyKind::Var, default_font_map()),
            (
                "palette",
                PropertyKind::Var,
                QmlValue::Map(BTreeMap::from([
                    ("window".into(), QmlValue::String("#f0f0f0".into())),
                    ("windowText".into(), QmlValue::String("#202020".into())),
                    ("base".into(), QmlValue::String("#ffffff".into())),
                    ("alternateBase".into(), QmlValue::String("#f5f5f5".into())),
                    ("text".into(), QmlValue::String("#202020".into())),
                    ("button".into(), QmlValue::String("#e8e8e8".into())),
                    ("buttonText".into(), QmlValue::String("#202020".into())),
                    ("highlight".into(), QmlValue::String("#308cc6".into())),
                    ("highlightedText".into(), QmlValue::String("#ffffff".into())),
                    ("mid".into(), QmlValue::String("#a0a0a0".into())),
                    ("dark".into(), QmlValue::String("#808080".into())),
                    ("light".into(), QmlValue::String("#ffffff".into())),
                    ("shadow".into(), QmlValue::String("#404040".into())),
                ])),
            ),
            ("locale", PropertyKind::Var, QmlValue::Undefined),
            ("mirrored", PropertyKind::Bool, QmlValue::Bool(false)),
            ("hoverEnabled", PropertyKind::Bool, QmlValue::Bool(false)),
            ("hovered", PropertyKind::Bool, QmlValue::Bool(false)),
            ("wheelEnabled", PropertyKind::Bool, QmlValue::Bool(false)),
            ("focusPolicy", PropertyKind::Int, QmlValue::Number(0.0)),
            ("styleName", PropertyKind::String, QmlValue::String(String::new())),
            ("spacing", PropertyKind::Real, QmlValue::Number(0.0)),
            ("visible", PropertyKind::Bool, QmlValue::Bool(true)),
            ("clip", PropertyKind::Bool, QmlValue::Bool(false)),
        ] {
            ensure_prop(meta, prop, kind, value);
        }
        if implicit_width > 0.0 {
            set_prop(meta, "implicitWidth", PropertyKind::Real, QmlValue::Number(implicit_width), false);
        }
        if implicit_height > 0.0 {
            set_prop(meta, "implicitHeight", PropertyKind::Real, QmlValue::Number(implicit_height), false);
        }
        for (signal, params) in [
            ("pressed", vec![]),
            ("released", vec![]),
            ("canceled", vec![]),
            ("clicked", vec![]),
            ("doubleClicked", vec![]),
            ("toggled", vec![]),
            ("pressedChanged", vec![]),
            ("hoveredChanged", vec![]),
        ] {
            ensure_signal(meta, signal, &params);
        }
    });
}

fn abstract_button_type(
    engine: &mut Engine,
    name: &str,
    implicit_width: f64,
    implicit_height: f64,
    auto_exclusive_default: bool,
    checkable_default: bool,
) {
    control_base(engine, name, implicit_width, implicit_height);
    mutate_type(engine, name, |meta| {
        for (prop, kind, value) in [
            ("text", PropertyKind::String, QmlValue::String(String::new())),
            ("icon", PropertyKind::Var, icon_map()),
            ("display", PropertyKind::Int, QmlValue::Number(0.0)),
            ("checkable", PropertyKind::Bool, QmlValue::Bool(checkable_default)),
            ("checked", PropertyKind::Bool, QmlValue::Bool(false)),
            ("autoExclusive", PropertyKind::Bool, QmlValue::Bool(auto_exclusive_default)),
            ("autoRepeat", PropertyKind::Bool, QmlValue::Bool(false)),
            ("autoRepeatDelay", PropertyKind::Int, QmlValue::Number(300.0)),
            ("autoRepeatInterval", PropertyKind::Int, QmlValue::Number(100.0)),
            ("flat", PropertyKind::Bool, QmlValue::Bool(false)),
            ("highlighted", PropertyKind::Bool, QmlValue::Bool(false)),
            ("pressed", PropertyKind::Bool, QmlValue::Bool(false)),
            ("down", PropertyKind::Bool, QmlValue::Bool(false)),
            ("hovered", PropertyKind::Bool, QmlValue::Bool(false)),
            ("checkState", PropertyKind::Int, QmlValue::Number(0.0)),
            ("tristate", PropertyKind::Bool, QmlValue::Bool(false)),
            ("action", PropertyKind::Var, QmlValue::Undefined),
            ("indicator", PropertyKind::Var, QmlValue::Undefined),
            ("implicitIndicatorWidth", PropertyKind::Real, QmlValue::Number(0.0)),
            ("implicitIndicatorHeight", PropertyKind::Real, QmlValue::Number(0.0)),
        ] {
            ensure_prop(meta, prop, kind, value);
        }
        for (signal, params) in [
            ("clicked", vec![]),
            ("doubleClicked", vec![]),
            ("pressAndHold", vec![]),
            ("pressed", vec![]),
            ("released", vec![]),
            ("canceled", vec![]),
            ("toggled", vec![]),
            ("checkedChanged", vec![]),
            ("checkStateChanged", vec![]),
            ("pressedChanged", vec![]),
            ("downChanged", vec![]),
            ("hoveredChanged", vec![]),
        ] {
            ensure_signal(meta, signal, &params);
        }
        for (method, params) in [
            ("click", vec![]),
            ("toggle", vec![]),
            ("press", vec![]),
            ("release", vec![]),
            ("cancel", vec![]),
            ("animateClick", vec![]),
            ("hold", vec![]),
        ] {
            ensure_method(meta, method, &params);
        }
    });
}

fn register_window_types(engine: &mut Engine) {
    for name in ["Window", "ApplicationWindow", "AbstractApplicationWindow"] {
        mutate_type(engine, name, |meta| {
            item_common(meta);
            if meta.default_property.is_none() {
                meta.default_property = Some("data".into());
            }
            for (prop, kind, value) in [
                ("title", PropertyKind::String, QmlValue::String(String::new())),
                ("color", PropertyKind::Color, QmlValue::String("#ffffff".into())),
                ("flags", PropertyKind::Int, QmlValue::Number(0.0)),
                ("modality", PropertyKind::Int, QmlValue::Number(0.0)),
                ("visibility", PropertyKind::Int, QmlValue::Number(1.0)),
                ("active", PropertyKind::Bool, QmlValue::Bool(false)),
                ("contentItem", PropertyKind::Var, QmlValue::Undefined),
                ("background", PropertyKind::Var, QmlValue::Undefined),
                ("screen", PropertyKind::Var, QmlValue::Undefined),
                ("minimumWidth", PropertyKind::Int, QmlValue::Number(0.0)),
                ("minimumHeight", PropertyKind::Int, QmlValue::Number(0.0)),
                ("maximumWidth", PropertyKind::Int, QmlValue::Number(16777215.0)),
                ("maximumHeight", PropertyKind::Int, QmlValue::Number(16777215.0)),
                ("menuBar", PropertyKind::Var, QmlValue::Undefined),
                ("header", PropertyKind::Var, QmlValue::Undefined),
                ("footer", PropertyKind::Var, QmlValue::Undefined),
                ("overlay", PropertyKind::Var, QmlValue::Undefined),
                ("statusBar", PropertyKind::Var, QmlValue::Undefined),
                ("wideScreen", PropertyKind::Bool, QmlValue::Bool(false)),
                ("globalDrawer", PropertyKind::Var, QmlValue::Undefined),
                ("contextDrawer", PropertyKind::Var, QmlValue::Undefined),
                ("pageStack", PropertyKind::Var, QmlValue::Undefined),
                ("palette", PropertyKind::Var, QmlValue::Undefined),
                ("font", PropertyKind::Var, default_font_map()),
            ] {
                ensure_prop(meta, prop, kind, value);
            }
            set_prop(meta, "visible", PropertyKind::Bool, QmlValue::Bool(false), false);
            for (signal, params) in [
                ("closing", vec!["close"]),
                ("activeChanged", vec![]),
                ("activeFocusItemChanged", vec![]),
                ("visibilityChanged", vec![]),
                ("titleChanged", vec![]),
                ("colorChanged", vec![]),
            ] {
                ensure_signal(meta, signal, &params);
            }
            for (method, params) in [
                ("show", vec![]),
                ("hide", vec![]),
                ("close", vec![]),
                ("requestActivate", vec![]),
                ("requestUpdate", vec![]),
                ("showMaximized", vec![]),
                ("showMinimized", vec![]),
                ("showFullScreen", vec![]),
                ("showNormal", vec![]),
                ("showPassiveNotification", vec!["message", "timeout", "callback"]),
                ("showMessage", vec!["message"]),
                ("openDialog", vec!["dialog"]),
                ("closeDialog", vec![]),
            ] {
                ensure_method(meta, method, &params);
            }
        });
    }
}

fn register_controls_types(engine: &mut Engine) {
    register_window_types(engine);

    control_base(engine, "Control", 0.0, 0.0);

    // Basic text / label controls.
    control_base(engine, "Label", 0.0, 0.0);
    mutate_type(engine, "Label", |meta| {
        for (prop, kind, value) in [
            ("text", PropertyKind::String, QmlValue::String(String::new())),
            ("color", PropertyKind::Color, QmlValue::String("#202020".into())),
            ("textFormat", PropertyKind::Int, QmlValue::Number(0.0)),
            ("horizontalAlignment", PropertyKind::Int, QmlValue::Number(0.0)),
            ("verticalAlignment", PropertyKind::Int, QmlValue::Number(0.0)),
            ("wrapMode", PropertyKind::Int, QmlValue::Number(0.0)),
            ("elide", PropertyKind::Int, QmlValue::Number(0.0)),
            ("maximumLineCount", PropertyKind::Int, QmlValue::Number(0.0)),
            ("lineHeight", PropertyKind::Real, QmlValue::Number(1.0)),
            ("truncated", PropertyKind::Bool, QmlValue::Bool(false)),
            ("textHasOverflowed", PropertyKind::Bool, QmlValue::Bool(false)),
        ] {
            ensure_prop(meta, prop, kind, value);
        }
        for signal in ["linkActivated", "linkHovered", "textChanged"] {
            ensure_signal(meta, signal, if signal.starts_with("link") { &["link"] } else { &[] });
        }
    });

    // Control variants.
    for (name, w, h) in [
        ("Button", 80.0, 32.0),
        ("ToolButton", 32.0, 32.0),
        ("CheckBox", 120.0, 28.0),
        ("RadioButton", 120.0, 28.0),
        ("Switch", 48.0, 28.0),
        ("ItemDelegate", 120.0, 36.0),
    ] {
        let auto_exclusive = name == "RadioButton";
        let checkable = matches!(name, "CheckBox" | "RadioButton" | "Switch");
        abstract_button_type(engine, name, w, h, auto_exclusive, checkable);
    }
    mutate_type(engine, "Switch", |meta| {
        for (prop, kind, value) in [
            ("position", PropertyKind::Real, QmlValue::Number(0.0)),
            ("visualPosition", PropertyKind::Real, QmlValue::Number(0.0)),
            ("indicator", PropertyKind::Var, QmlValue::Undefined),
        ] {
            ensure_prop(meta, prop, kind, value);
        }
    });
    mutate_type(engine, "ToolButton", |meta| {
        for (prop, kind, value) in [
            ("autoRaise", PropertyKind::Bool, QmlValue::Bool(false)),
            ("menu", PropertyKind::Var, QmlValue::Undefined),
            ("popup", PropertyKind::Var, QmlValue::Undefined),
            ("arrow", PropertyKind::Var, QmlValue::Undefined),
        ] {
            ensure_prop(meta, prop, kind, value);
        }
    });
    mutate_type(engine, "ItemDelegate", |meta| {
        for (prop, kind, value) in [
            ("text", PropertyKind::String, QmlValue::String(String::new())),
            ("icon", PropertyKind::Var, icon_map()),
            ("highlighted", PropertyKind::Bool, QmlValue::Bool(false)),
            ("highlightedText", PropertyKind::String, QmlValue::String(String::new())),
            ("display", PropertyKind::Int, QmlValue::Number(0.0)),
            ("background", PropertyKind::Var, QmlValue::Undefined),
            ("contentItem", PropertyKind::Var, QmlValue::Undefined),
        ] {
            ensure_prop(meta, prop, kind, value);
        }
    });

    // Slider / range controls.
    control_base(engine, "Slider", 160.0, 24.0);
    mutate_type(engine, "Slider", |meta| {
        for (prop, kind, value) in [
            ("from", PropertyKind::Real, QmlValue::Number(0.0)),
            ("to", PropertyKind::Real, QmlValue::Number(1.0)),
            ("value", PropertyKind::Real, QmlValue::Number(0.0)),
            ("stepSize", PropertyKind::Real, QmlValue::Number(0.0)),
            ("orientation", PropertyKind::Int, QmlValue::Number(1.0)),
            ("pressed", PropertyKind::Bool, QmlValue::Bool(false)),
            ("position", PropertyKind::Real, QmlValue::Number(0.0)),
            ("visualPosition", PropertyKind::Real, QmlValue::Number(0.0)),
            ("snapMode", PropertyKind::Int, QmlValue::Number(0.0)),
            ("live", PropertyKind::Bool, QmlValue::Bool(true)),
            ("invertable", PropertyKind::Bool, QmlValue::Bool(false)),
            ("touchDragTarget", PropertyKind::Real, QmlValue::Number(0.0)),
            ("handle", PropertyKind::Var, QmlValue::Undefined),
            ("horizontal", PropertyKind::Bool, QmlValue::Bool(true)),
            ("vertical", PropertyKind::Bool, QmlValue::Bool(false)),
        ] {
            ensure_prop(meta, prop, kind, value);
        }
        for signal in ["moved", "pressedChanged", "valueChanged", "positionChanged"] {
            ensure_signal(meta, signal, &[]);
        }
        for method in ["increase", "decrease", "setValue"] {
            ensure_method(meta, method, if method == "setValue" { &["value"] } else { &[] });
        }
    });

    control_base(engine, "ProgressBar", 160.0, 12.0);
    mutate_type(engine, "ProgressBar", |meta| {
        for (prop, kind, value) in [
            ("from", PropertyKind::Real, QmlValue::Number(0.0)),
            ("to", PropertyKind::Real, QmlValue::Number(1.0)),
            ("value", PropertyKind::Real, QmlValue::Number(0.0)),
            ("indeterminate", PropertyKind::Bool, QmlValue::Bool(false)),
            ("orientation", PropertyKind::Int, QmlValue::Number(1.0)),
            ("position", PropertyKind::Real, QmlValue::Number(0.0)),
            ("visualPosition", PropertyKind::Real, QmlValue::Number(0.0)),
            ("reverse", PropertyKind::Bool, QmlValue::Bool(false)),
        ] {
            ensure_prop(meta, prop, kind, value);
        }
    });

    control_base(engine, "BusyIndicator", 48.0, 48.0);
    mutate_type(engine, "BusyIndicator", |meta| {
        ensure_prop(meta, "running", PropertyKind::Bool, QmlValue::Bool(true));
        ensure_prop(meta, "indicator", PropertyKind::Var, QmlValue::Undefined);
    });

    // TextField / TextArea.
    for (name, w, h) in [("TextField", 160.0, 32.0), ("TextArea", 200.0, 80.0)] {
        control_base(engine, name, w, h);
        mutate_type(engine, name, |meta| {
            for (prop, kind, value, readonly) in [
                ("text", PropertyKind::String, QmlValue::String(String::new()), false),
                ("color", PropertyKind::Color, QmlValue::String("#202020".into()), false),
                ("selectByMouse", PropertyKind::Bool, QmlValue::Bool(false), false),
                ("selectedTextColor", PropertyKind::Color, QmlValue::String("#ffffff".into()), false),
                ("selectionColor", PropertyKind::Color, QmlValue::String("#308cc6".into()), false),
                ("echoMode", PropertyKind::Int, QmlValue::Number(0.0), false),
                ("horizontalAlignment", PropertyKind::Int, QmlValue::Number(0.0), false),
                ("verticalAlignment", PropertyKind::Int, QmlValue::Number(0.0), false),
                ("wrapMode", PropertyKind::Int, QmlValue::Number(0.0), false),
                ("placeholderText", PropertyKind::String, QmlValue::String(String::new()), false),
                ("placeholderTextColor", PropertyKind::Color, QmlValue::String("#808080".into()), false),
                ("readOnly", PropertyKind::Bool, QmlValue::Bool(false), false),
                ("passwordCharacter", PropertyKind::String, QmlValue::String("•".into()), false),
                ("passwordMaskDelay", PropertyKind::Int, QmlValue::Number(0.0), false),
                ("validator", PropertyKind::Var, QmlValue::Undefined, false),
                ("inputMask", PropertyKind::String, QmlValue::String(String::new()), false),
                ("inputMethodHints", PropertyKind::Int, QmlValue::Number(0.0), false),
                ("maxLength", PropertyKind::Int, QmlValue::Number(32767.0), false),
                ("length", PropertyKind::Int, QmlValue::Number(0.0), true),
                ("acceptableInput", PropertyKind::Bool, QmlValue::Bool(true), true),
                ("displayText", PropertyKind::String, QmlValue::String(String::new()), true),
                ("selectedText", PropertyKind::String, QmlValue::String(String::new()), true),
                ("cursorPosition", PropertyKind::Int, QmlValue::Number(0.0), false),
                ("selectionStart", PropertyKind::Int, QmlValue::Number(0.0), false),
                ("selectionEnd", PropertyKind::Int, QmlValue::Number(0.0), false),
                ("cursorVisible", PropertyKind::Bool, QmlValue::Bool(false), false),
                ("activeFocusOnPress", PropertyKind::Bool, QmlValue::Bool(true), false),
                ("persistentSelection", PropertyKind::Bool, QmlValue::Bool(false), false),
                ("renderType", PropertyKind::Int, QmlValue::Number(0.0), false),
                ("topPadding", PropertyKind::Real, QmlValue::Number(6.0), false),
                ("bottomPadding", PropertyKind::Real, QmlValue::Number(6.0), false),
                ("leftPadding", PropertyKind::Real, QmlValue::Number(8.0), false),
                ("rightPadding", PropertyKind::Real, QmlValue::Number(8.0), false),
            ] {
                ensure_prop(meta, prop, kind, value);
                if readonly {
                    if let Some(p) = meta.properties.iter_mut().find(|p| p.name == prop) {
                        p.readonly = true;
                    }
                }
            }
            for (signal, params) in [
                ("textEdited", vec!["text"]),
                ("editingFinished", vec![]),
                ("accepted", vec![]),
                ("rejected", vec![]),
                ("textChanged", vec![]),
                ("placeholderTextChanged", vec![]),
                ("echoModeChanged", vec![]),
            ] {
                ensure_signal(meta, signal, &params);
            }
            for (method, params) in [
                ("select", vec!["start", "end"]),
                ("selectAll", vec![]),
                ("deselect", vec![]),
                ("clear", vec![]),
                ("copy", vec![]),
                ("cut", vec![]),
                ("paste", vec![]),
                ("undo", vec![]),
                ("redo", vec![]),
                ("insert", vec!["position", "text"]),
                ("remove", vec!["start", "end"]),
                ("ensureVisible", vec!["position"]),
            ] {
                ensure_method(meta, method, &params);
            }
        });
    }
    mutate_type(engine, "TextField", |meta| {
        ensure_prop(meta, "passwordCharacter", PropertyKind::String, QmlValue::String("•".into()));
        ensure_prop(meta, "echoMode", PropertyKind::Int, QmlValue::Number(0.0));
    });

    // Scroll views and bars.
    control_base(engine, "ScrollView", 160.0, 120.0);
    mutate_type(engine, "ScrollView", |meta| {
        for (prop, kind, value) in [
            ("contentWidth", PropertyKind::Real, QmlValue::Number(0.0)),
            ("contentHeight", PropertyKind::Real, QmlValue::Number(0.0)),
            ("contentX", PropertyKind::Real, QmlValue::Number(0.0)),
            ("contentY", PropertyKind::Real, QmlValue::Number(0.0)),
            ("flickableItem", PropertyKind::Var, QmlValue::Undefined),
            ("horizontal", PropertyKind::Var, QmlValue::Undefined),
            ("vertical", PropertyKind::Var, QmlValue::Undefined),
            ("ScrollBar.horizontal", PropertyKind::Var, QmlValue::Undefined),
            ("ScrollBar.vertical", PropertyKind::Var, QmlValue::Undefined),
        ] {
            ensure_prop(meta, prop, kind, value);
        }
    });
    control_base(engine, "ScrollBar", 12.0, 12.0);
    mutate_type(engine, "ScrollBar", |meta| {
        for (prop, kind, value) in [
            ("size", PropertyKind::Real, QmlValue::Number(0.0)),
            ("position", PropertyKind::Real, QmlValue::Number(0.0)),
            ("active", PropertyKind::Bool, QmlValue::Bool(false)),
            ("orientation", PropertyKind::Int, QmlValue::Number(1.0)),
            ("policy", PropertyKind::Int, QmlValue::Number(0.0)),
            ("pressed", PropertyKind::Bool, QmlValue::Bool(false)),
            ("interactive", PropertyKind::Bool, QmlValue::Bool(true)),
            ("minimumSize", PropertyKind::Real, QmlValue::Number(0.0)),
            ("stepSize", PropertyKind::Real, QmlValue::Number(0.0)),
            ("pressedChanged", PropertyKind::Var, QmlValue::Undefined),
        ] {
            ensure_prop(meta, prop, kind, value);
        }
        ensure_signal(meta, "pressedChanged", &[]);
        ensure_signal(meta, "activeChanged", &[]);
        ensure_method(meta, "increase", &[]);
        ensure_method(meta, "decrease", &[]);
    });

    // Menus.
    control_base(engine, "Menu", 180.0, 0.0);
    mutate_type(engine, "Menu", |meta| {
        for (prop, kind, value) in [
            ("title", PropertyKind::String, QmlValue::String(String::new())),
            ("icon", PropertyKind::Var, icon_map()),
            ("open", PropertyKind::Bool, QmlValue::Bool(false)),
            ("opened", PropertyKind::Bool, QmlValue::Bool(false)),
            ("modal", PropertyKind::Bool, QmlValue::Bool(false)),
            ("cascade", PropertyKind::Bool, QmlValue::Bool(false)),
            ("overlap", PropertyKind::Real, QmlValue::Number(0.0)),
            ("dim", PropertyKind::Bool, QmlValue::Bool(false)),
            ("count", PropertyKind::Int, QmlValue::Number(0.0)),
            ("currentIndex", PropertyKind::Int, QmlValue::Number(-1.0)),
            ("currentItem", PropertyKind::Var, QmlValue::Null),
            ("highlightedIndex", PropertyKind::Int, QmlValue::Number(-1.0)),
            ("highlightedItem", PropertyKind::Var, QmlValue::Null),
            ("menuItems", PropertyKind::List, QmlValue::Array(Vec::new())),
            ("contentData", PropertyKind::List, QmlValue::Array(Vec::new())),
            ("contentItem", PropertyKind::Var, QmlValue::Undefined),
            ("background", PropertyKind::Var, QmlValue::Undefined),
            ("parentMenu", PropertyKind::Var, QmlValue::Undefined),
            ("subMenu", PropertyKind::Var, QmlValue::Undefined),
            ("closePolicy", PropertyKind::Int, QmlValue::Number(0.0)),
        ] {
            ensure_prop(meta, prop, kind, value);
        }
        for signal in ["opened", "closed", "aboutToShow", "aboutToHide", "triggered"] {
            ensure_signal(meta, signal, if signal == "triggered" { &["action"] } else { &[] });
        }
        for (method, params) in [
            ("open", vec![]),
            ("close", vec![]),
            ("popup", vec!["x", "y"]),
            ("addItem", vec!["item"]),
            ("insertItem", vec!["index", "item"]),
            ("removeItem", vec!["index"]),
            ("takeItem", vec!["index"]),
            ("clear", vec![]),
            ("itemAt", vec!["index"]),
        ] {
            ensure_method(meta, method, &params);
        }
    });

    // MenuItem / MenuSeparator are lightweight objects.
    mutate_type(engine, "MenuItem", |meta| {
        item_common(meta);
        if meta.default_property.is_none() {
            meta.default_property = Some("data".into());
        }
        for (prop, kind, value) in [
            ("text", PropertyKind::String, QmlValue::String(String::new())),
            ("icon", PropertyKind::Var, icon_map()),
            ("enabled", PropertyKind::Bool, QmlValue::Bool(true)),
            ("visible", PropertyKind::Bool, QmlValue::Bool(true)),
            ("checkable", PropertyKind::Bool, QmlValue::Bool(false)),
            ("checked", PropertyKind::Bool, QmlValue::Bool(false)),
            ("highlighted", PropertyKind::Bool, QmlValue::Bool(false)),
            ("menu", PropertyKind::Var, QmlValue::Undefined),
            ("subMenu", PropertyKind::Var, QmlValue::Undefined),
            ("arrow", PropertyKind::Var, QmlValue::Undefined),
        ] {
            ensure_prop(meta, prop, kind, value);
        }
        for signal in ["triggered", "toggled", "hoveredChanged", "highlighted"] {
            ensure_signal(meta, signal, &[]);
        }
        for method in ["trigger", "click"] {
            ensure_method(meta, method, &[]);
        }
    });
    mutate_type(engine, "MenuSeparator", |meta| {
        item_common(meta);
        if meta.default_property.is_none() {
            meta.default_property = Some("data".into());
        }
        ensure_prop(meta, "visible", PropertyKind::Bool, QmlValue::Bool(true));
        ensure_prop(meta, "enabled", PropertyKind::Bool, QmlValue::Bool(false));
    });

    // ComboBox.
    control_base(engine, "ComboBox", 160.0, 32.0);
    mutate_type(engine, "ComboBox", |meta| {
        for (prop, kind, value) in [
            ("model", PropertyKind::Var, QmlValue::Undefined),
            ("textRole", PropertyKind::String, QmlValue::String("text".into())),
            ("valueRole", PropertyKind::String, QmlValue::String(String::new())),
            ("currentIndex", PropertyKind::Int, QmlValue::Number(0.0)),
            ("currentText", PropertyKind::String, QmlValue::String(String::new())),
            ("currentValue", PropertyKind::Var, QmlValue::Undefined),
            ("displayText", PropertyKind::String, QmlValue::String(String::new())),
            ("count", PropertyKind::Int, QmlValue::Number(0.0)),
            ("editable", PropertyKind::Bool, QmlValue::Bool(false)),
            ("acceptableInput", PropertyKind::Bool, QmlValue::Bool(true)),
            ("flat", PropertyKind::Bool, QmlValue::Bool(false)),
            ("highlightedIndex", PropertyKind::Int, QmlValue::Number(-1.0)),
            ("delegate", PropertyKind::Var, QmlValue::Undefined),
            ("indicator", PropertyKind::Var, QmlValue::Undefined),
            ("popup", PropertyKind::Var, QmlValue::Undefined),
        ] {
            ensure_prop(meta, prop, kind, value);
        }
        for (signal, params) in [
            ("activated", vec!["index"]),
            ("highlighted", vec!["index"]),
            ("accepted", vec![]),
            ("currentIndexChanged", vec![]),
            ("currentTextChanged", vec![]),
            ("currentValueChanged", vec![]),
            ("countChanged", vec![]),
            ("editableChanged", vec![]),
        ] {
            ensure_signal(meta, signal, &params);
        }
        for (method, params) in [
            ("indexOf", vec!["text"]),
            ("textAt", vec!["index"]),
            ("find", vec!["text", "flags"]),
            ("select", vec!["index"]),
            ("selectAll", vec![]),
            ("incrementCurrentIndex", vec![]),
            ("decrementCurrentIndex", vec![]),
            ("setCurrentIndex", vec!["index"]),
        ] {
            ensure_method(meta, method, &params);
        }
    });

    // Tabs.
    control_base(engine, "TabBar", 200.0, 40.0);
    mutate_type(engine, "TabBar", |meta| {
        for (prop, kind, value) in [
            ("count", PropertyKind::Int, QmlValue::Number(0.0)),
            ("currentIndex", PropertyKind::Int, QmlValue::Number(0.0)),
            ("currentItem", PropertyKind::Var, QmlValue::Null),
            ("position", PropertyKind::Int, QmlValue::Number(0.0)),
            ("tabBar", PropertyKind::Var, QmlValue::Undefined),
        ] {
            ensure_prop(meta, prop, kind, value);
        }
        for signal in ["currentIndexChanged", "countChanged", "currentItemChanged"] {
            ensure_signal(meta, signal, &[]);
        }
        for (method, params) in [
            ("addItem", vec!["item"]),
            ("insertItem", vec!["index", "item"]),
            ("removeItem", vec!["index"]),
            ("takeItem", vec!["index"]),
            ("itemAt", vec!["index"]),
        ] {
            ensure_method(meta, method, &params);
        }
    });
    abstract_button_type(engine, "TabButton", 80.0, 40.0, false, true);
    mutate_type(engine, "TabButton", |meta| {
        for (prop, kind, value) in [
            ("tabBar", PropertyKind::Var, QmlValue::Undefined),
            ("flat", PropertyKind::Bool, QmlValue::Bool(false)),
        ] {
            ensure_prop(meta, prop, kind, value);
        }
    });

    // StackView.
    mutate_type(engine, "StackView", |meta| {
        item_common(meta);
        if meta.default_property.is_none() {
            meta.default_property = Some("data".into());
        }
        for (prop, kind, value) in [
            ("initialItem", PropertyKind::Var, QmlValue::Undefined),
            ("currentItem", PropertyKind::Var, QmlValue::Null),
            ("depth", PropertyKind::Int, QmlValue::Number(0.0)),
            ("busy", PropertyKind::Bool, QmlValue::Bool(false)),
            ("transition", PropertyKind::Var, QmlValue::Undefined),
            ("pushEnter", PropertyKind::Var, QmlValue::Undefined),
            ("pushExit", PropertyKind::Var, QmlValue::Undefined),
            ("popEnter", PropertyKind::Var, QmlValue::Undefined),
            ("popExit", PropertyKind::Var, QmlValue::Undefined),
            ("replaceEnter", PropertyKind::Var, QmlValue::Undefined),
            ("replaceExit", PropertyKind::Var, QmlValue::Undefined),
        ] {
            ensure_prop(meta, prop, kind, value);
        }
        for (signal, params) in [
            ("pushed", vec![]),
            ("popped", vec![]),
            ("replaced", vec![]),
            ("activated", vec![]),
            ("deactivated", vec![]),
            ("depthChanged", vec![]),
            ("currentItemChanged", vec![]),
            ("busyChanged", vec![]),
            ("emptied", vec![]),
        ] {
            ensure_signal(meta, signal, &params);
        }
        for (method, params) in [
            ("push", vec!["item", "properties"]),
            ("pop", vec!["item"]),
            ("replace", vec!["item", "properties"]),
            ("clear", vec![]),
            ("find", vec!["callback"]),
            ("currentItem", vec![]),
        ] {
            ensure_method(meta, method, &params);
        }
    });

    // Popups and Dialogs.
    control_base(engine, "Popup", 0.0, 0.0);
    mutate_type(engine, "Popup", |meta| {
        for (prop, kind, value) in [
            ("open", PropertyKind::Bool, QmlValue::Bool(false)),
            ("visible", PropertyKind::Bool, QmlValue::Bool(false)),
            ("modal", PropertyKind::Bool, QmlValue::Bool(false)),
            ("dim", PropertyKind::Bool, QmlValue::Bool(false)),
            ("focus", PropertyKind::Bool, QmlValue::Bool(true)),
            ("closePolicy", PropertyKind::Int, QmlValue::Number(0.0)),
            ("x", PropertyKind::Real, QmlValue::Number(0.0)),
            ("y", PropertyKind::Real, QmlValue::Number(0.0)),
            ("width", PropertyKind::Real, QmlValue::Number(0.0)),
            ("height", PropertyKind::Real, QmlValue::Number(0.0)),
            ("implicitWidth", PropertyKind::Real, QmlValue::Number(0.0)),
            ("implicitHeight", PropertyKind::Real, QmlValue::Number(0.0)),
            ("margins", PropertyKind::Real, QmlValue::Number(0.0)),
            ("topMargin", PropertyKind::Real, QmlValue::Number(-1.0)),
            ("bottomMargin", PropertyKind::Real, QmlValue::Number(-1.0)),
            ("leftMargin", PropertyKind::Real, QmlValue::Number(-1.0)),
            ("rightMargin", PropertyKind::Real, QmlValue::Number(-1.0)),
            ("parent", PropertyKind::Var, QmlValue::Undefined),
            ("anchor", PropertyKind::Var, QmlValue::Undefined),
            ("transformOrigin", PropertyKind::Int, QmlValue::Number(0.0)),
            ("scale", PropertyKind::Real, QmlValue::Number(1.0)),
            ("opacity", PropertyKind::Real, QmlValue::Number(1.0)),
            ("clip", PropertyKind::Bool, QmlValue::Bool(false)),
            ("z", PropertyKind::Real, QmlValue::Number(0.0)),
            ("padding", PropertyKind::Real, QmlValue::Number(0.0)),
            ("leftPadding", PropertyKind::Real, QmlValue::Number(0.0)),
            ("rightPadding", PropertyKind::Real, QmlValue::Number(0.0)),
            ("topPadding", PropertyKind::Real, QmlValue::Number(0.0)),
            ("bottomPadding", PropertyKind::Real, QmlValue::Number(0.0)),
            ("background", PropertyKind::Var, QmlValue::Undefined),
            ("contentItem", PropertyKind::Var, QmlValue::Undefined),
            ("enter", PropertyKind::Var, QmlValue::Undefined),
            ("exit", PropertyKind::Var, QmlValue::Undefined),
        ] {
            ensure_prop(meta, prop, kind, value);
        }
        for signal in [
            "opened",
            "closed",
            "aboutToShow",
            "aboutToHide",
            "openedChanged",
            "closedChanged",
            "visibleChanged",
        ] {
            ensure_signal(meta, signal, &[]);
        }
        for method in ["open", "close"] {
            ensure_method(meta, method, &[]);
        }
    });
    control_base(engine, "Dialog", 240.0, 160.0);
    mutate_type(engine, "Dialog", |meta| {
        for (prop, kind, value) in [
            ("title", PropertyKind::String, QmlValue::String(String::new())),
            ("open", PropertyKind::Bool, QmlValue::Bool(false)),
            ("visible", PropertyKind::Bool, QmlValue::Bool(false)),
            ("modal", PropertyKind::Bool, QmlValue::Bool(true)),
            ("focus", PropertyKind::Bool, QmlValue::Bool(true)),
            ("standardButtons", PropertyKind::Int, QmlValue::Number(0.0)),
            ("result", PropertyKind::Int, QmlValue::Number(0.0)),
            ("parent", PropertyKind::Var, QmlValue::Undefined),
            ("x", PropertyKind::Real, QmlValue::Number(0.0)),
            ("y", PropertyKind::Real, QmlValue::Number(0.0)),
            ("width", PropertyKind::Real, QmlValue::Number(240.0)),
            ("height", PropertyKind::Real, QmlValue::Number(160.0)),
            ("implicitWidth", PropertyKind::Real, QmlValue::Number(240.0)),
            ("implicitHeight", PropertyKind::Real, QmlValue::Number(160.0)),
            ("contentItem", PropertyKind::Var, QmlValue::Undefined),
            ("background", PropertyKind::Var, QmlValue::Undefined),
            ("header", PropertyKind::Var, QmlValue::Undefined),
            ("footer", PropertyKind::Var, QmlValue::Undefined),
            ("font", PropertyKind::Var, default_font_map()),
        ] {
            ensure_prop(meta, prop, kind, value);
        }
        for signal in [
            "accepted",
            "rejected",
            "applied",
            "reset",
            "discarded",
            "helpRequested",
            "opened",
            "closed",
            "aboutToShow",
            "aboutToHide",
            "resultChanged",
            "standardButtonsChanged",
        ] {
            ensure_signal(meta, signal, &[]);
        }
        for (method, params) in [
            ("open", vec![]),
            ("close", vec![]),
            ("accept", vec![]),
            ("reject", vec![]),
            ("done", vec!["result"]),
        ] {
            ensure_method(meta, method, &params);
        }
    });
    control_base(engine, "DialogButtonBox", 200.0, 40.0);
    mutate_type(engine, "DialogButtonBox", |meta| {
        for (prop, kind, value) in [
            ("standardButtons", PropertyKind::Int, QmlValue::Number(0.0)),
            ("buttonBox", PropertyKind::Var, QmlValue::Undefined),
        ] {
            ensure_prop(meta, prop, kind, value);
        }
        ensure_method(meta, "button", &["which"]);
        ensure_signal(meta, "accepted", &[]);
        ensure_signal(meta, "rejected", &[]);
        ensure_signal(meta, "clicked", &["button"]);
    });
    control_base(engine, "DialogButton", 80.0, 32.0);
    mutate_type(engine, "DialogButton", |meta| {
        for (prop, kind, value) in [
            ("text", PropertyKind::String, QmlValue::String(String::new())),
            ("enabled", PropertyKind::Bool, QmlValue::Bool(true)),
            ("flat", PropertyKind::Bool, QmlValue::Bool(false)),
            ("highlighted", PropertyKind::Bool, QmlValue::Bool(false)),
        ] {
            ensure_prop(meta, prop, kind, value);
        }
        ensure_signal(meta, "clicked", &[]);
        ensure_method(meta, "click", &[]);
    });

    // Pages, panes, frames, tool bars and headers/footers.
    for name in ["Page", "Pane", "Frame", "ScrollablePage"] {
        control_base(engine, name, 0.0, 0.0);
    }
    mutate_type(engine, "Page", |meta| {
        for (prop, kind, value) in [
            ("title", PropertyKind::String, QmlValue::String(String::new())),
            ("header", PropertyKind::Var, QmlValue::Undefined),
            ("footer", PropertyKind::Var, QmlValue::Undefined),
            ("actions", PropertyKind::Var, QmlValue::Undefined),
            ("flickable", PropertyKind::Var, QmlValue::Undefined),
            ("globalToolBar", PropertyKind::Var, QmlValue::Undefined),
            ("supportsRefreshing", PropertyKind::Bool, QmlValue::Bool(false)),
            ("refreshing", PropertyKind::Bool, QmlValue::Bool(false)),
            ("isPaused", PropertyKind::Bool, QmlValue::Bool(false)),
        ] {
            ensure_prop(meta, prop, kind, value);
        }
        for signal in ["refreshingChanged", "pooled", "reused"] {
            ensure_signal(meta, signal, &[]);
        }
        ensure_method(meta, "close", &[]);
    });
    mutate_type(engine, "ScrollablePage", |meta| {
        for (prop, kind, value) in [
            ("title", PropertyKind::String, QmlValue::String(String::new())),
            ("header", PropertyKind::Var, QmlValue::Undefined),
            ("footer", PropertyKind::Var, QmlValue::Undefined),
            ("actions", PropertyKind::Var, QmlValue::Undefined),
            ("flickable", PropertyKind::Var, QmlValue::Undefined),
            ("contentHeight", PropertyKind::Real, QmlValue::Number(0.0)),
            ("scrollable", PropertyKind::Bool, QmlValue::Bool(true)),
        ] {
            ensure_prop(meta, prop, kind, value);
        }
    });
    for name in ["ToolBar", "ApplicationHeader", "Header", "Footer"] {
        control_base(engine, name, 0.0, 40.0);
        mutate_type(engine, name, |meta| {
            for (prop, kind, value) in [
                ("position", PropertyKind::Int, QmlValue::Number(0.0)),
                ("title", PropertyKind::String, QmlValue::String(String::new())),
                ("subtitle", PropertyKind::String, QmlValue::String(String::new())),
                ("leftActions", PropertyKind::List, QmlValue::Array(Vec::new())),
                ("rightActions", PropertyKind::List, QmlValue::Array(Vec::new())),
                ("actions", PropertyKind::Var, QmlValue::Undefined),
                ("toolBar", PropertyKind::Var, QmlValue::Undefined),
                ("layoutDirection", PropertyKind::Int, QmlValue::Number(0.0)),
            ] {
                ensure_prop(meta, prop, kind, value);
            }
        });
    }
    control_base(engine, "TabButton", 80.0, 40.0);

    // PageIndicator.
    control_base(engine, "PageIndicator", 120.0, 16.0);
    mutate_type(engine, "PageIndicator", |meta| {
        for (prop, kind, value) in [
            ("count", PropertyKind::Int, QmlValue::Number(0.0)),
            ("currentIndex", PropertyKind::Int, QmlValue::Number(0.0)),
            ("interactive", PropertyKind::Bool, QmlValue::Bool(false)),
            ("delegate", PropertyKind::Var, QmlValue::Undefined),
        ] {
            ensure_prop(meta, prop, kind, value);
        }
        ensure_signal(meta, "currentIndexChanged", &[]);
        ensure_method(meta, "setCurrentIndex", &["index"]);
    });

    // Layouts: FormLayout (QtQuick.Layouts / Kirigami).
    mutate_type(engine, "FormLayout", |meta| {
        item_common(meta);
        meta.default_property = Some("data".into());
        meta.builtin = qml_runtime::BuiltinKind::Layout;
        for (prop, kind, value) in [
            ("columns", PropertyKind::Int, QmlValue::Number(2.0)),
            ("rows", PropertyKind::Int, QmlValue::Number(0.0)),
            ("spacing", PropertyKind::Real, QmlValue::Number(0.0)),
            ("rowSpacing", PropertyKind::Real, QmlValue::Number(0.0)),
            ("columnSpacing", PropertyKind::Real, QmlValue::Number(0.0)),
            ("labelAlignment", PropertyKind::Int, QmlValue::Number(0.0)),
            ("fieldGrowthPolicy", PropertyKind::Int, QmlValue::Number(0.0)),
            ("rowWrapPolicy", PropertyKind::Int, QmlValue::Number(0.0)),
            ("horizontalSpacing", PropertyKind::Real, QmlValue::Number(0.0)),
            ("verticalSpacing", PropertyKind::Real, QmlValue::Number(0.0)),
        ] {
            ensure_prop(meta, prop, kind, value);
        }
    });

    // Action.
    mutate_type(engine, "Action", |meta| {
        for (prop, kind, value, readonly) in [
            ("text", PropertyKind::String, QmlValue::String(String::new()), false),
            ("icon", PropertyKind::Var, QmlValue::Undefined, false),
            ("shortcut", PropertyKind::String, QmlValue::String(String::new()), false),
            ("shortcuts", PropertyKind::List, QmlValue::Array(Vec::new()), false),
            ("enabled", PropertyKind::Bool, QmlValue::Bool(true), false),
            ("visible", PropertyKind::Bool, QmlValue::Bool(true), false),
            ("checkable", PropertyKind::Bool, QmlValue::Bool(false), false),
            ("checked", PropertyKind::Bool, QmlValue::Bool(false), false),
            ("tooltip", PropertyKind::String, QmlValue::String(String::new()), false),
            ("separator", PropertyKind::Bool, QmlValue::Bool(false), false),
            ("menu", PropertyKind::Var, QmlValue::Undefined, false),
            ("triggered", PropertyKind::Bool, QmlValue::Bool(false), true),
        ] {
            ensure_prop(meta, prop, kind, value);
            if readonly {
                if let Some(p) = meta.properties.iter_mut().find(|p| p.name == prop) {
                    p.readonly = true;
                }
            }
        }
        for signal in ["triggered", "toggled", "changed", "checkedChanged"] {
            ensure_signal(meta, signal, &[]);
        }
        for method in ["trigger", "toggle"] {
            ensure_method(meta, method, &[]);
        }
    });

    // Misc controls that shells import from QtQuick.Controls / Kirigami.
    for (name, w, h) in [
        ("AbstractButton", 80.0, 32.0),
        ("CheckDelegate", 120.0, 36.0),
        ("RadioDelegate", 120.0, 36.0),
        ("SwitchDelegate", 120.0, 36.0),
        ("RoundButton", 40.0, 40.0),
        ("DelayButton", 120.0, 32.0),
        ("SpinBox", 120.0, 32.0),
        ("RangeSlider", 160.0, 24.0),
        ("Tumbler", 120.0, 120.0),
        ("SwipeDelegate", 120.0, 36.0),
        ("SwipeView", 200.0, 160.0),
        ("SplitView", 200.0, 160.0),
        ("Drawer", 240.0, 320.0),
        ("ToolTip", 120.0, 32.0),
        ("GroupBox", 200.0, 120.0),
        ("Container", 120.0, 80.0),
        ("HeaderView", 120.0, 32.0),
    ] {
        control_base(engine, name, w, h);
    }
    for name in ["CheckDelegate", "RadioDelegate", "SwitchDelegate", "SwipeDelegate", "RoundButton", "DelayButton"] {
        mutate_type(engine, name, |meta| {
            for (prop, kind, value) in [
                ("text", PropertyKind::String, QmlValue::String(String::new())),
                ("checked", PropertyKind::Bool, QmlValue::Bool(false)),
                ("checkable", PropertyKind::Bool, QmlValue::Bool(name == "CheckDelegate" || name == "RadioDelegate" || name == "SwitchDelegate")),
                ("highlighted", PropertyKind::Bool, QmlValue::Bool(false)),
                ("pressed", PropertyKind::Bool, QmlValue::Bool(false)),
            ] {
                ensure_prop(meta, prop, kind, value);
            }
            for signal in ["clicked", "pressed", "released", "toggled", "checkedChanged"] {
                ensure_signal(meta, signal, &[]);
            }
            ensure_method(meta, "click", &[]);
            ensure_method(meta, "toggle", &[]);
        });
    }
    for name in ["SpinBox", "RangeSlider"] {
        mutate_type(engine, name, |meta| {
            for (prop, kind, value) in [
                ("from", PropertyKind::Real, QmlValue::Number(0.0)),
                ("to", PropertyKind::Real, QmlValue::Number(100.0)),
                ("value", PropertyKind::Real, QmlValue::Number(0.0)),
                ("stepSize", PropertyKind::Real, QmlValue::Number(1.0)),
                ("first", PropertyKind::Real, QmlValue::Number(0.0)),
                ("second", PropertyKind::Real, QmlValue::Number(100.0)),
                ("editable", PropertyKind::Bool, QmlValue::Bool(false)),
                ("wrap", PropertyKind::Bool, QmlValue::Bool(false)),
            ] {
                ensure_prop(meta, prop, kind, value);
            }
        });
    }
    for name in ["Drawer", "ToolTip"] {
        mutate_type(engine, name, |meta| {
            for (prop, kind, value) in [
                ("open", PropertyKind::Bool, QmlValue::Bool(false)),
                ("opened", PropertyKind::Bool, QmlValue::Bool(false)),
                ("visible", PropertyKind::Bool, QmlValue::Bool(false)),
                ("modal", PropertyKind::Bool, QmlValue::Bool(false)),
                ("text", PropertyKind::String, QmlValue::String(String::new())),
                ("delay", PropertyKind::Int, QmlValue::Number(0.0)),
                ("timeout", PropertyKind::Int, QmlValue::Number(-1.0)),
            ] {
                ensure_prop(meta, prop, kind, value);
            }
            for signal in ["opened", "closed", "openedChanged", "closedChanged"] {
                ensure_signal(meta, signal, &[]);
            }
            for method in ["open", "close"] {
                ensure_method(meta, method, &[]);
            }
        });
    }

    // Popup-like controls start hidden.
    for name in ["Menu", "Popup", "Dialog", "Drawer", "ToolTip"] {
        mutate_type(engine, name, |meta| {
            set_prop(meta, "visible", PropertyKind::Bool, QmlValue::Bool(false), false);
        });
    }

    // Enums.
    install_control_enums(engine);
}

fn install_control_enums(engine: &mut Engine) {
    install_enum(engine, "AbstractButton", &[
        ("Abort", 0.0), ("Retry", 1.0), ("Ignore", 2.0), ("Ok", 3.0), ("Cancel", 4.0),
        ("Close", 5.0), ("Yes", 6.0), ("No", 7.0),
    ]);
    install_enum(engine, "Control", &[("LeftToRight", 0.0), ("RightToLeft", 1.0)]);
    install_enum(engine, "Label", &[
        ("ElideNone", 0.0), ("ElideRight", 1.0), ("ElideLeft", 2.0), ("ElideMiddle", 3.0),
        ("NoWrap", 0.0), ("WordWrap", 1.0), ("WrapAnywhere", 2.0), ("Wrap", 3.0),
        ("PlainText", 0.0), ("StyledText", 1.0), ("AutoText", 2.0), ("RichText", 3.0), ("MarkdownText", 4.0),
    ]);
    install_enum(engine, "Button", &[
        ("Normal", 0.0), ("Highlighted", 1.0),
    ]);
    install_enum(engine, "CheckBox", &[
        ("Unchecked", 0.0), ("PartiallyChecked", 1.0), ("Checked", 2.0),
    ]);
    install_enum(engine, "RadioButton", &[
        ("Unchecked", 0.0), ("PartiallyChecked", 1.0), ("Checked", 2.0),
    ]);
    install_enum(engine, "Switch", &[
        ("Unchecked", 0.0), ("PartiallyChecked", 1.0), ("Checked", 2.0),
    ]);
    install_enum(engine, "Slider", &[
        ("NoSnap", 0.0), ("SnapAlways", 1.0), ("SnapOnRelease", 2.0),
    ]);
    install_enum(engine, "ProgressBar", &[
        ("Horizontal", 1.0), ("Vertical", 2.0),
    ]);
    install_enum(engine, "TextField", &[
        ("Normal", 0.0), ("Password", 1.0), ("NoEcho", 2.0), ("PasswordEchoOnEdit", 3.0),
        ("AlignLeft", 1.0), ("AlignRight", 2.0), ("AlignHCenter", 4.0),
        ("AlignTop", 32.0), ("AlignBottom", 64.0), ("AlignVCenter", 128.0),
    ]);
    install_enum(engine, "TextArea", &[
        ("PlainText", 0.0), ("StyledText", 1.0), ("AutoText", 2.0), ("RichText", 3.0), ("MarkdownText", 4.0),
        ("NoWrap", 0.0), ("WordWrap", 1.0), ("WrapAnywhere", 2.0), ("Wrap", 3.0),
        ("AlignLeft", 1.0), ("AlignRight", 2.0), ("AlignHCenter", 4.0),
        ("AlignTop", 32.0), ("AlignBottom", 64.0), ("AlignVCenter", 128.0),
    ]);
    install_enum(engine, "ScrollBar", &[
        ("AsNeeded", 0.0), ("AlwaysOff", 1.0), ("AlwaysOn", 2.0),
        ("Horizontal", 1.0), ("Vertical", 2.0),
    ]);
    install_enum(engine, "ScrollView", &[
        ("ScrollBarAsNeeded", 0.0), ("ScrollBarAlwaysOff", 1.0), ("ScrollBarAlwaysOn", 2.0),
    ]);
    install_enum(engine, "Menu", &[
        ("CloseOnPressOutside", 0.0), ("CloseOnPressOutsideParent", 1.0),
        ("CloseOnReleaseOutside", 2.0), ("CloseOnReleaseOutsideParent", 3.0),
        ("CloseOnEscapePress", 4.0),
    ]);
    install_enum(engine, "Popup", &[
        ("CloseOnPressOutside", 0.0), ("CloseOnPressOutsideParent", 1.0),
        ("CloseOnReleaseOutside", 2.0), ("CloseOnReleaseOutsideParent", 3.0),
        ("CloseOnEscapePress", 4.0),
        ("NoDim", 0.0), ("Dim", 1.0),
    ]);
    install_enum(engine, "Dialog", &[
        ("Rejected", 0.0), ("Accepted", 1.0),
        ("Ok", 1024.0), ("Save", 2048.0), ("SaveAll", 4096.0),
        ("Open", 8192.0), ("Yes", 16384.0), ("YesToAll", 32768.0),
        ("No", 65536.0), ("NoToAll", 131072.0), ("Abort", 262144.0),
        ("Retry", 524288.0), ("Ignore", 1048576.0), ("Close", 2097152.0),
        ("Cancel", 4194304.0), ("Discard", 8388608.0), ("Help", 16777216.0),
        ("Apply", 33554432.0), ("Reset", 67108864.0), ("RestoreDefaults", 134217728.0),
        ("NoButton", 0.0),
    ]);
    install_enum(engine, "DialogButtonBox", &[
        ("Ok", 1024.0), ("Save", 2048.0), ("SaveAll", 4096.0),
        ("Open", 8192.0), ("Yes", 16384.0), ("YesToAll", 32768.0),
        ("No", 65536.0), ("NoToAll", 131072.0), ("Abort", 262144.0),
        ("Retry", 524288.0), ("Ignore", 1048576.0), ("Close", 2097152.0),
        ("Cancel", 4194304.0), ("Discard", 8388608.0), ("Help", 16777216.0),
        ("Apply", 33554432.0), ("Reset", 67108864.0), ("RestoreDefaults", 134217728.0),
        ("NoButton", 0.0),
    ]);
    install_enum(engine, "ComboBox", &[
        ("NoSnap", 0.0), ("SnapAlways", 1.0), ("SnapOnRelease", 2.0),
    ]);
    install_enum(engine, "TabBar", &[
        ("Header", 0.0), ("Footer", 1.0),
    ]);
    install_enum(engine, "ToolBar", &[
        ("Header", 0.0), ("Footer", 1.0),
    ]);
    install_enum(engine, "ApplicationWindow", &[
        ("Automatic", 0.0), ("Dark", 1.0), ("Light", 2.0),
    ]);
    install_enum(engine, "StackView", &[
        ("Immediate", 0.0), ("Animated", 1.0),
    ]);
    install_enum(engine, "SpinBox", &[
        ("Up", 0.0), ("Down", 1.0),
    ]);
}

// ---------------------------------------------------------------------------
// Native hooks
// ---------------------------------------------------------------------------

#[derive(Default)]
struct ControlsRegistry {
    menus: Vec<ObjectId>,
    tabbars: Vec<ObjectId>,
    combos: Vec<ObjectId>,
}

struct ButtonState {
    syncing: bool,
    pressed: bool,
}

fn install_button_hooks(engine: &mut Engine, type_name: &'static str) {
    engine.register_native_factory(type_name, move |engine, object| {
        let state = Rc::new(RefCell::new(ButtonState { syncing: false, pressed: false }));

        // Keep checkState and checked in sync.
        {
            let state = state.clone();
            engine.register_native_property_listener(object, "checked", move |engine, object, _n, value| {
                if state.borrow().syncing {
                    return;
                }
                let checked = boolean(Some(value), false);
                let checkable = get_bool(engine, object, "checkable", false);
                state.borrow_mut().syncing = true;
                set_if_changed(
                    engine,
                    object,
                    "checkState",
                    QmlValue::Number(if checked { 2.0 } else { 0.0 }),
                );
                state.borrow_mut().syncing = false;
                if checkable {
                    emit(engine, object, "toggled", Vec::new());
                    if checked {
                        // Auto-exclusive siblings (radio buttons) clear.
                        if get_bool(engine, object, "autoExclusive", false) {
                            if let Some(parent) = engine.parent(object) {
                                let siblings = engine.children(parent).to_vec();
                                for sibling in siblings {
                                    if sibling == object {
                                        continue;
                                    }
                                    if engine.type_name(sibling) != Some(type_name) {
                                        continue;
                                    }
                                    if get_bool(engine, sibling, "autoExclusive", false)
                                        && get_bool(engine, sibling, "checked", false)
                                    {
                                        let _ = engine.set_property(sibling, "checked", QmlValue::Bool(false));
                                    }
                                }
                            }
                        }
                    }
                }
            });
        }
        {
            let state = state.clone();
            engine.register_native_property_listener(object, "checkState", move |engine, object, _n, value| {
                if state.borrow().syncing {
                    return;
                }
                let cs = num(Some(value), 0.0).round() as i32;
                let checked = cs == 2;
                state.borrow_mut().syncing = true;
                set_if_changed(engine, object, "checked", QmlValue::Bool(checked));
                state.borrow_mut().syncing = false;
            });
        }
        {
            let state = state.clone();
            engine.register_native_property_listener(object, "pressed", move |engine, object, _n, value| {
                let pressed = boolean(Some(value), false);
                let old = state.borrow().pressed;
                if old == pressed {
                    return;
                }
                state.borrow_mut().pressed = pressed;
                if pressed {
                    emit(engine, object, "pressed", Vec::new());
                } else {
                    emit(engine, object, "released", Vec::new());
                }
            });
        }
        // Keep Switch position/visualPosition in sync.
        {
            engine.register_native_property_listener(object, "checked", move |engine, object, _n, value| {
                if engine.type_name(object) == Some("Switch") {
                    let pos = if boolean(Some(value), false) { 1.0 } else { 0.0 };
                    set_if_changed(engine, object, "position", QmlValue::Number(pos));
                    set_if_changed(engine, object, "visualPosition", QmlValue::Number(pos));
                }
            });
        }

        let click_state = state.clone();
        engine.register_native_method(object, "press", move |engine, object, _args| {
            if !get_bool(engine, object, "enabled", true) {
                return Ok(QmlValue::Undefined);
            }
            let _ = engine.set_property(object, "pressed", QmlValue::Bool(true));
            let _ = engine.set_property(object, "down", QmlValue::Bool(true));
            Ok(QmlValue::Undefined)
        });
        engine.register_native_method(object, "release", move |engine, object, _args| {
            let _ = engine.set_property(object, "pressed", QmlValue::Bool(false));
            let _ = engine.set_property(object, "down", QmlValue::Bool(false));
            Ok(QmlValue::Undefined)
        });
        engine.register_native_method(object, "cancel", |engine, object, _args| {
            let _ = engine.set_property(object, "pressed", QmlValue::Bool(false));
            let _ = engine.set_property(object, "down", QmlValue::Bool(false));
            emit_now(engine, object, "canceled", Vec::new());
            Ok(QmlValue::Undefined)
        });
        let click_state = click_state.clone();
        engine.register_native_method(object, "click", move |engine, object, _args| {
            if !get_bool(engine, object, "enabled", true) {
                return Ok(QmlValue::Undefined);
            }
            let _ = click_state.borrow();
            // Emit the pressed/released/clicked sequence.
            let _ = engine.set_property(object, "pressed", QmlValue::Bool(true));
            let _ = engine.set_property(object, "down", QmlValue::Bool(true));
            let _ = engine.set_property(object, "pressed", QmlValue::Bool(false));
            let _ = engine.set_property(object, "down", QmlValue::Bool(false));
            if get_bool(engine, object, "checkable", false) && engine.type_name(object) != Some("TabButton") {
                let next = !get_bool(engine, object, "checked", false);
                let _ = engine.set_property(object, "checked", QmlValue::Bool(next));
            }
            if engine.type_name(object) == Some("TabButton") {
                if let Some(parent) = engine.parent(object) {
                    if engine.type_name(parent) == Some("TabBar") {
                        let siblings: Vec<ObjectId> = engine
                            .children(parent)
                            .iter()
                            .copied()
                            .filter(|id| engine.type_name(*id) == Some("TabButton"))
                            .collect();
                        if let Some(index) = siblings.iter().position(|id| *id == object) {
                            let _ = engine.set_property(parent, "currentIndex", QmlValue::Number(index as f64));
                        }
                    }
                }
            }
            emit_now(engine, object, "clicked", Vec::new());
            Ok(QmlValue::Undefined)
        });
        engine.register_native_method(object, "animateClick", |engine, object, _args| {
            let _ = engine.invoke(object, "click", Vec::new());
            Ok(QmlValue::Undefined)
        });
        engine.register_native_method(object, "hold", |_engine, _object, _args| Ok(QmlValue::Undefined));
        engine.register_native_method(object, "toggle", |engine, object, _args| {
            if !get_bool(engine, object, "checkable", false) {
                return Ok(QmlValue::Undefined);
            }
            let next = !get_bool(engine, object, "checked", false);
            let _ = engine.set_property(object, "checked", QmlValue::Bool(next));
            Ok(QmlValue::Undefined)
        });
        // Native methods are re-registered after QML definitions? no.
    });
}

fn normalize_slider(engine: &mut Engine, object: ObjectId, sync: bool) {
    let from = get_num(engine, object, "from", 0.0);
    let to = get_num(engine, object, "to", 1.0);
    let step = get_num(engine, object, "stepSize", 0.0);
    let (lo, hi) = if from <= to { (from, to) } else { (to, from) };
    let mut value = get_num(engine, object, "value", 0.0);
    if !value.is_finite() {
        value = lo;
    }
    value = value.clamp(lo, hi);
    if step > 0.0 {
        let base = if from <= to { from } else { to };
        value = base + ((value - base) / step).round() * step;
        value = value.clamp(lo, hi);
        value = (value * 1_000_000_000.0).round() / 1_000_000_000.0;
    }
    if (value - get_num(engine, object, "value", 0.0)).abs() > 1e-9 {
        set_if_changed(engine, object, "value", QmlValue::Number(value));
    }
    let pos = if (hi - lo).abs() < 1e-12 {
        0.0
    } else {
        (value - lo) / (hi - lo)
    };
    let visual = if get_bool(engine, object, "invertable", false) {
        1.0 - pos
    } else {
        pos
    };
    set_if_changed(engine, object, "position", QmlValue::Number(pos));
    set_if_changed(engine, object, "visualPosition", QmlValue::Number(visual));
    let _ = sync;
}

fn install_slider_hooks(engine: &mut Engine) {
    engine.register_native_factory("Slider", |engine, object| {
        let syncing = Rc::new(RefCell::new(false));
        let changed = Rc::new(RefCell::new(false));
        for prop in ["from", "to", "stepSize", "value", "invertable"] {
            let syncing = syncing.clone();
            let changed = changed.clone();
            engine.register_native_property_listener(object, prop, move |engine, object, name, _v| {
                if *syncing.borrow() {
                    return;
                }
                let prev = get_num(engine, object, "value", 0.0);
                *syncing.borrow_mut() = true;
                normalize_slider(engine, object, false);
                *syncing.borrow_mut() = false;
                let now = get_num(engine, object, "value", 0.0);
                if name == "value" || (now - prev).abs() > 1e-9 || *changed.borrow() {
                    emit(engine, object, "moved", Vec::new());
                    *changed.borrow_mut() = false;
                }
            });
        }
        engine.register_native_method(object, "increase", |engine, object, _args| {
            let from = get_num(engine, object, "from", 0.0);
            let to = get_num(engine, object, "to", 1.0);
            let step = get_num(engine, object, "stepSize", 0.0);
            let delta = if step > 0.0 { step } else { ((to - from).abs() / 10.0).max(0.01) };
            let value = get_num(engine, object, "value", 0.0);
            let _ = engine.set_property(object, "value", QmlValue::Number(value + delta));
            Ok(QmlValue::Undefined)
        });
        engine.register_native_method(object, "decrease", |engine, object, _args| {
            let from = get_num(engine, object, "from", 0.0);
            let to = get_num(engine, object, "to", 1.0);
            let step = get_num(engine, object, "stepSize", 0.0);
            let delta = if step > 0.0 { step } else { ((to - from).abs() / 10.0).max(0.01) };
            let value = get_num(engine, object, "value", 0.0);
            let _ = engine.set_property(object, "value", QmlValue::Number(value - delta));
            Ok(QmlValue::Undefined)
        });
        engine.register_native_method(object, "setValue", |engine, object, args| {
            let value = args.first().map(|v| num(Some(v), 0.0)).unwrap_or(0.0);
            let _ = engine.set_property(object, "value", QmlValue::Number(value));
            Ok(QmlValue::Undefined)
        });
        // Initial normalization after load via flush hook is unnecessary; values
        // set in QML trigger the listeners above. Normalize defaults on create.
        normalize_slider(engine, object, true);
    });
}

fn install_progress_hooks(engine: &mut Engine) {
    engine.register_native_factory("ProgressBar", |engine, object| {
        let syncing = Rc::new(RefCell::new(false));
        for prop in ["from", "to", "value", "reverse"] {
            let syncing = syncing.clone();
            engine.register_native_property_listener(object, prop, move |engine, object, _n, _v| {
                if *syncing.borrow() {
                    return;
                }
                *syncing.borrow_mut() = true;
                let from = get_num(engine, object, "from", 0.0);
                let to = get_num(engine, object, "to", 1.0);
                let (lo, hi) = if from <= to { (from, to) } else { (to, from) };
                let mut value = get_num(engine, object, "value", 0.0).clamp(lo, hi);
                if !value.is_finite() {
                    value = lo;
                }
                set_if_changed(engine, object, "value", QmlValue::Number(value));
                let pos = if (hi - lo).abs() < 1e-12 { 0.0 } else { (value - lo) / (hi - lo) };
                let visual = if get_bool(engine, object, "reverse", false) { 1.0 - pos } else { pos };
                set_if_changed(engine, object, "position", QmlValue::Number(pos));
                set_if_changed(engine, object, "visualPosition", QmlValue::Number(visual));
                *syncing.borrow_mut() = false;
            });
        }
        *syncing.borrow_mut() = true;
        let from = get_num(engine, object, "from", 0.0);
        let to = get_num(engine, object, "to", 1.0);
        let value = get_num(engine, object, "value", 0.0).clamp(from.min(to), from.max(to));
        set_if_changed(engine, object, "value", QmlValue::Number(value));
        let pos = if (to - from).abs() < 1e-12 { 0.0 } else { (value - from) / (to - from) };
        set_if_changed(engine, object, "position", QmlValue::Number(pos));
        set_if_changed(engine, object, "visualPosition", QmlValue::Number(pos));
        *syncing.borrow_mut() = false;
    });
}

fn text_display(text: &str, echo_mode: i64, editing_focus: bool, password_char: &str) -> String {
    if echo_mode == 2 {
        return String::new();
    }
    let masked = match echo_mode {
        1 => true,
        3 => !editing_focus,
        _ => false,
    };
    if !masked {
        return text.to_string();
    }
    let ch = password_char.chars().next().unwrap_or('•');
    text.chars().map(|_| ch).collect()
}

fn install_text_hooks(engine: &mut Engine) {
    for type_name in ["TextField", "TextArea"] {
        engine.register_native_factory(type_name, move |engine, object| {
            let _ = engine.add_binding(
                object,
                "acceptableInput",
                "text.length <= maxLength && (inputMask.length === 0 || __kani_input_mask_complete(text, inputMask)) && (validator ? (validator.validate ? (validator.bottom === validator.bottom && validator.top === validator.top && validator.validate(text) === 0) : true) : true)",
            );
            let sync = Rc::new(RefCell::new(false));
            for prop in ["text", "echoMode", "passwordCharacter", "activeFocus", "focus"] {
                let sync = sync.clone();
                engine.register_native_property_listener(object, prop, move |engine, object, _n, _v| {
                    if *sync.borrow() {
                        return;
                    }
                    *sync.borrow_mut() = true;
                    let text = get_string(engine, object, "text");
                    let len = text.chars().count() as f64;
                    set_if_changed(engine, object, "length", QmlValue::Number(len));
                    let echo = get_num(engine, object, "echoMode", 0.0).round() as i64;
                    let focus = get_bool(engine, object, "activeFocus", false) || get_bool(engine, object, "focus", false);
                    let pw = get_string(engine, object, "passwordCharacter");
                    let display = text_display(&text, echo, focus, &pw);
                    set_if_changed(engine, object, "displayText", QmlValue::String(display));
                    let start = get_num(engine, object, "selectionStart", 0.0) as usize;
                    let end = get_num(engine, object, "selectionEnd", 0.0) as usize;
                    let chars: Vec<char> = text.chars().collect();
                    let (a, b) = (start.min(chars.len()), end.min(chars.len()));
                    let selected: String = if a < b { chars[a..b].iter().collect() } else { String::new() };
                    set_if_changed(engine, object, "selectedText", QmlValue::String(selected));
                    *sync.borrow_mut() = false;
                });
            }
            engine.register_native_method(object, "clear", |engine, object, _args| {
                let _ = engine.set_property(object, "text", QmlValue::String(String::new()));
                Ok(QmlValue::Undefined)
            });
            engine.register_native_method(object, "selectAll", |engine, object, _args| {
                let len = get_string(engine, object, "text").chars().count() as f64;
                let _ = engine.set_property(object, "selectionStart", QmlValue::Number(0.0));
                let _ = engine.set_property(object, "selectionEnd", QmlValue::Number(len));
                Ok(QmlValue::Undefined)
            });
            engine.register_native_method(object, "select", |engine, object, args| {
                let len = get_string(engine, object, "text").chars().count() as f64;
                let start = args.first().map(|v| num(Some(v), 0.0)).unwrap_or(0.0).clamp(0.0, len);
                let end = args.get(1).map(|v| num(Some(v), len)).unwrap_or(len).clamp(0.0, len);
                let _ = engine.set_property(object, "selectionStart", QmlValue::Number(start));
                let _ = engine.set_property(object, "selectionEnd", QmlValue::Number(end));
                Ok(QmlValue::Undefined)
            });
            engine.register_native_method(object, "deselect", |engine, object, _args| {
                let pos = get_num(engine, object, "cursorPosition", 0.0);
                let _ = engine.set_property(object, "selectionStart", QmlValue::Number(pos));
                let _ = engine.set_property(object, "selectionEnd", QmlValue::Number(pos));
                Ok(QmlValue::Undefined)
            });
            engine.register_native_method(object, "copy", |engine, object, _args| {
                let text = get_string(engine, object, "text");
                let start = get_num(engine, object, "selectionStart", 0.0) as usize;
                let end = get_num(engine, object, "selectionEnd", 0.0) as usize;
                let chars: Vec<char> = text.chars().collect();
                let (a, b) = (start.min(chars.len()), end.min(chars.len()));
                if a < b {
                    engine.set_clipboard_text(chars[a..b].iter().collect::<String>());
                }
                Ok(QmlValue::Undefined)
            });
            engine.register_native_method(object, "cut", |engine, object, _args| {
                let text = get_string(engine, object, "text");
                let start = get_num(engine, object, "selectionStart", 0.0) as usize;
                let end = get_num(engine, object, "selectionEnd", 0.0) as usize;
                let chars: Vec<char> = text.chars().collect();
                let (a, b) = (start.min(chars.len()), end.min(chars.len()));
                if a < b {
                    engine.set_clipboard_text(chars[a..b].iter().collect::<String>());
                    let mut out: String = chars[..a].iter().collect();
                    out.extend(chars[b..].iter());
                    let _ = engine.set_property(object, "text", QmlValue::String(out));
                    let _ = engine.set_property(object, "selectionStart", QmlValue::Number(a as f64));
                    let _ = engine.set_property(object, "selectionEnd", QmlValue::Number(a as f64));
                }
                Ok(QmlValue::Undefined)
            });
            engine.register_native_method(object, "paste", |engine, object, _args| {
                let clip = engine.clipboard_text();
                let _ = engine.set_property(object, "text", QmlValue::String(clip));
                Ok(QmlValue::Undefined)
            });
            engine.register_native_method(object, "undo", |_engine, _object, _args| Ok(QmlValue::Undefined));
            engine.register_native_method(object, "redo", |_engine, _object, _args| Ok(QmlValue::Undefined));
            engine.register_native_method(object, "ensureVisible", |_engine, _object, _args| Ok(QmlValue::Undefined));
            engine.register_native_method(object, "insert", |engine, object, args| {
                let pos = args.first().map(|v| num(Some(v), 0.0)).unwrap_or(0.0) as usize;
                let insert = args.get(1).map(|v| string(Some(v))).unwrap_or_default();
                let text = get_string(engine, object, "text");
                let mut chars: Vec<char> = text.chars().collect();
                let at = pos.min(chars.len());
                let inserted: Vec<char> = insert.chars().collect();
                chars.splice(at..at, inserted);
                let _ = engine.set_property(object, "text", QmlValue::String(chars.into_iter().collect()));
                Ok(QmlValue::Undefined)
            });
            engine.register_native_method(object, "remove", |engine, object, args| {
                let start = args.first().map(|v| num(Some(v), 0.0)).unwrap_or(0.0) as usize;
                let end = args.get(1).map(|v| num(Some(v), start as f64)).unwrap_or(start as f64) as usize;
                let text = get_string(engine, object, "text");
                let chars: Vec<char> = text.chars().collect();
                let a = start.min(chars.len());
                let b = end.max(a).min(chars.len());
                let mut out: String = chars[..a].iter().collect();
                out.extend(chars[b..].iter());
                let _ = engine.set_property(object, "text", QmlValue::String(out));
                Ok(QmlValue::Undefined)
            });
            // Initialize derived fields.
            let text = get_string(engine, object, "text");
            let _ = engine.set_property(object, "length", QmlValue::Number(text.chars().count() as f64));
            let _ = engine.set_property(object, "displayText", QmlValue::String(text));
        });
    }
}

fn install_window_hooks(engine: &mut Engine) {
    for type_name in ["Window", "ApplicationWindow", "AbstractApplicationWindow"] {
        engine.register_native_factory(type_name, move |engine, object| {
            engine.register_native_method(object, "show", |engine, object, _args| {
                let _ = engine.set_property(object, "visible", QmlValue::Bool(true));
                let _ = engine.set_property(object, "visibility", QmlValue::Number(1.0));
                Ok(QmlValue::Undefined)
            });
            engine.register_native_method(object, "hide", |engine, object, _args| {
                let _ = engine.set_property(object, "visible", QmlValue::Bool(false));
                let _ = engine.set_property(object, "visibility", QmlValue::Number(0.0));
                Ok(QmlValue::Undefined)
            });
            engine.register_native_method(object, "close", |engine, object, _args| {
                let _ = engine.set_property(object, "visible", QmlValue::Bool(false));
                Ok(QmlValue::Undefined)
            });
            engine.register_native_method(object, "requestActivate", |engine, object, _args| {
                let _ = engine.set_property(object, "active", QmlValue::Bool(true));
                Ok(QmlValue::Undefined)
            });
            engine.register_native_method(object, "requestUpdate", |_e, _o, _a| Ok(QmlValue::Undefined));
            for (method, vis) in [
                ("showMaximized", 2.0),
                ("showMinimized", 1.0),
                ("showFullScreen", 3.0),
                ("showNormal", 0.0),
            ] {
                engine.register_native_method(object, method, move |engine, object, _args| {
                    let _ = engine.set_property(object, "visible", QmlValue::Bool(true));
                    let _ = engine.set_property(object, "visibility", QmlValue::Number(vis));
                    Ok(QmlValue::Undefined)
                });
            }
            engine.register_native_method(object, "showPassiveNotification", |_e, _o, _a| Ok(QmlValue::Undefined));
            engine.register_native_method(object, "showMessage", |_e, _o, _a| Ok(QmlValue::Undefined));
            engine.register_native_method(object, "openDialog", |_e, _o, _a| Ok(QmlValue::Undefined));
            engine.register_native_method(object, "closeDialog", |_e, _o, _a| Ok(QmlValue::Undefined));
        });
    }
}

fn sync_menu(engine: &mut Engine, menu: ObjectId) {
    let children: Vec<ObjectId> = engine.children(menu).to_vec();
    let mut items = Vec::new();
    for child in children {
        if matches!(engine.type_name(child), Some("MenuItem") | Some("MenuSeparator")) {
            items.push(QmlValue::Object(child));
        }
    }
    let count = items.len() as f64;
    set_if_changed(engine, menu, "count", QmlValue::Number(count));
    set_if_changed(engine, menu, "menuItems", QmlValue::Array(items.clone()));
    let current_index = get_num(engine, menu, "currentIndex", -1.0).round() as i64;
    let current = if current_index >= 0 && (current_index as usize) < items.len() {
        items[current_index as usize].clone()
    } else {
        QmlValue::Null
    };
    set_if_changed(engine, menu, "currentItem", current);
    let hi = get_num(engine, menu, "highlightedIndex", -1.0).round() as i64;
    let highlighted = if hi >= 0 && (hi as usize) < items.len() {
        items[hi as usize].clone()
    } else {
        QmlValue::Null
    };
    set_if_changed(engine, menu, "highlightedItem", highlighted);
}

fn popup_set(
    engine: &mut Engine,
    object: ObjectId,
    open: bool,
    guard: &Rc<RefCell<bool>>,
    last_open: &Rc<RefCell<bool>>,
) {
    if *guard.borrow() {
        return;
    }
    let was = *last_open.borrow()
        || get_bool(engine, object, "open", false)
        || get_bool(engine, object, "visible", false);
    *guard.borrow_mut() = true;
    set_if_changed(engine, object, "open", QmlValue::Bool(open));
    set_if_changed(engine, object, "visible", QmlValue::Bool(open));
    *last_open.borrow_mut() = open;
    *guard.borrow_mut() = false;
    if open && !was {
        emit(engine, object, "aboutToShow", Vec::new());
        emit(engine, object, "opened", Vec::new());
    } else if !open && was {
        emit(engine, object, "aboutToHide", Vec::new());
        emit(engine, object, "closed", Vec::new());
    }
}

fn install_popup_hooks(engine: &mut Engine) {
    for type_name in ["Popup", "Menu", "Dialog", "Drawer", "ToolTip"] {
        engine.register_native_factory(type_name, move |engine, object| {
            let guard = Rc::new(RefCell::new(false));
            let last_open = Rc::new(RefCell::new(false));
            for prop in ["open", "visible"] {
                let guard = guard.clone();
                let last_open = last_open.clone();
                engine.register_native_property_listener(object, prop, move |engine, object, prop_name, value| {
                    if *guard.borrow() {
                        return;
                    }
                    let open = boolean(Some(value), false);
                    *guard.borrow_mut() = true;
                    let other = if prop_name == "open" { "visible" } else { "open" };
                    set_if_changed(engine, object, other, QmlValue::Bool(open));
                    let prev = *last_open.borrow();
                    *last_open.borrow_mut() = open;
                    *guard.borrow_mut() = false;
                    if open && !prev {
                        emit(engine, object, "aboutToShow", Vec::new());
                        emit(engine, object, "opened", Vec::new());
                    } else if !open && prev {
                        emit(engine, object, "aboutToHide", Vec::new());
                        emit(engine, object, "closed", Vec::new());
                    }
                });
            }
            {
                let guard = guard.clone();
                let last_open = last_open.clone();
                engine.register_native_method(object, "open", move |engine, object, _args| {
                    popup_set(engine, object, true, &guard, &last_open);
                    Ok(QmlValue::Undefined)
                });
            }
            {
                let guard = guard.clone();
                let last_open = last_open.clone();
                engine.register_native_method(object, "close", move |engine, object, _args| {
                    popup_set(engine, object, false, &guard, &last_open);
                    Ok(QmlValue::Undefined)
                });
            }
            {
                let guard = guard.clone();
                let last_open = last_open.clone();
                engine.register_native_method(object, "popup", move |engine, object, args| {
                    if let Some(x) = args.first().and_then(QmlValue::as_f64) {
                        let _ = engine.set_property(object, "x", QmlValue::Number(x));
                    }
                    if let Some(y) = args.get(1).and_then(QmlValue::as_f64) {
                        let _ = engine.set_property(object, "y", QmlValue::Number(y));
                    }
                    popup_set(engine, object, true, &guard, &last_open);
                    Ok(QmlValue::Undefined)
                });
            }
            if type_name == "Dialog" {
                let guard_accept = guard.clone();
                let last_accept = last_open.clone();
                engine.register_native_method(object, "accept", move |engine, object, _args| {
                    let _ = engine.set_property(object, "result", QmlValue::Number(1.0));
                    emit_now(engine, object, "accepted", Vec::new());
                    popup_set(engine, object, false, &guard_accept, &last_accept);
                    Ok(QmlValue::Undefined)
                });
                let guard_reject = guard.clone();
                let last_reject = last_open.clone();
                engine.register_native_method(object, "reject", move |engine, object, _args| {
                    let _ = engine.set_property(object, "result", QmlValue::Number(0.0));
                    emit_now(engine, object, "rejected", Vec::new());
                    popup_set(engine, object, false, &guard_reject, &last_reject);
                    Ok(QmlValue::Undefined)
                });
                let guard_done = guard.clone();
                let last_done = last_open.clone();
                engine.register_native_method(object, "done", move |engine, object, args| {
                    let result = args.first().map(|v| num(Some(v), 0.0)).unwrap_or(0.0);
                    let _ = engine.set_property(object, "result", QmlValue::Number(result));
                    if (result - 1.0).abs() < 0.5 {
                        emit_now(engine, object, "accepted", Vec::new());
                    } else if result.abs() < 0.5 {
                        emit_now(engine, object, "rejected", Vec::new());
                    }
                    popup_set(engine, object, false, &guard_done, &last_done);
                    Ok(QmlValue::Undefined)
                });
            }
        });
    }
}

fn install_menu_hooks(engine: &mut Engine, registry: Rc<RefCell<ControlsRegistry>>) {
    engine.register_native_factory("Menu", {
        let registry = registry.clone();
        move |_engine, object| {
            registry.borrow_mut().menus.push(object);
        }
    });
    engine.register_native_factory("MenuItem", |engine, object| {
        let toggle = Rc::new(RefCell::new(false));
        engine.register_native_method(object, "trigger", move |engine, object, _args| {
            if !get_bool(engine, object, "enabled", true) {
                return Ok(QmlValue::Undefined);
            }
            if get_bool(engine, object, "checkable", false) && !*toggle.borrow() {
                *toggle.borrow_mut() = true;
                let next = !get_bool(engine, object, "checked", false);
                let _ = engine.set_property(object, "checked", QmlValue::Bool(next));
                *toggle.borrow_mut() = false;
                emit_now(engine, object, "toggled", Vec::new());
            }
            emit_now(engine, object, "triggered", Vec::new());
            Ok(QmlValue::Undefined)
        });
        engine.register_native_method(object, "click", |engine, object, _args| {
            let _ = engine.invoke(object, "trigger", Vec::new());
            Ok(QmlValue::Undefined)
        });
    });
    // Menu clear/remove/take/itemAt support.
    engine.register_native_factory("Menu", |engine, object| {
        engine.register_native_method(object, "clear", |engine, object, _args| {
            let children: Vec<ObjectId> = engine.children(object).to_vec();
            for child in children {
                if matches!(engine.type_name(child), Some("MenuItem") | Some("MenuSeparator")) {
                    engine.destroy_object(child);
                }
            }
            sync_menu(engine, object);
            Ok(QmlValue::Undefined)
        });
        engine.register_native_method(object, "itemAt", |engine, object, args| {
            let index = args.first().map(|v| num(Some(v), -1.0)).unwrap_or(-1.0).round() as i64;
            let children: Vec<ObjectId> = engine
                .children(object)
                .iter()
                .copied()
                .filter(|id| matches!(engine.type_name(*id), Some("MenuItem") | Some("MenuSeparator")))
                .collect();
            if index >= 0 && (index as usize) < children.len() {
                return Ok(QmlValue::Object(children[index as usize]));
            }
            Ok(QmlValue::Null)
        });
        engine.register_native_method(object, "addItem", |engine, object, args| {
            if let Some(item) = args.first().and_then(QmlValue::as_object) {
                if engine.parent(item) != Some(object) {
                    if let Some(obj) = engine.object_mut(item) {
                        obj.parent = Some(object);
                    }
                    if let Some(parent_obj) = engine.object_mut(object) {
                        parent_obj.children.push(item);
                    }
                }
                sync_menu(engine, object);
            }
            Ok(QmlValue::Undefined)
        });
        engine.register_native_method(object, "insertItem", |engine, object, args| {
            let index = args.first().map(|v| num(Some(v), 0.0)).unwrap_or(0.0).round().max(0.0) as usize;
            let item = args.get(1).and_then(QmlValue::as_object);
            if let Some(item) = item {
                if engine.parent(item) == Some(object) {
                    if let Some(parent_obj) = engine.object_mut(object) {
                        parent_obj.children.retain(|id| *id != item);
                    }
                }
                if let Some(obj) = engine.object_mut(item) {
                    obj.parent = Some(object);
                }
                if let Some(parent_obj) = engine.object_mut(object) {
                    let at = index.min(parent_obj.children.len());
                    parent_obj.children.insert(at, item);
                }
                sync_menu(engine, object);
            }
            Ok(QmlValue::Undefined)
        });
        engine.register_native_method(object, "removeItem", |engine, object, args| {
            let item = args.first().and_then(QmlValue::as_object);
            if let Some(item) = item {
                if engine.parent(item) == Some(object) {
                    engine.destroy_object(item);
                }
            }
            sync_menu(engine, object);
            Ok(QmlValue::Undefined)
        });
        engine.register_native_method(object, "takeItem", |engine, object, args| {
            let index = args.first().map(|v| num(Some(v), -1.0)).unwrap_or(-1.0).round() as i64;
            let children: Vec<ObjectId> = engine
                .children(object)
                .iter()
                .copied()
                .filter(|id| matches!(engine.type_name(*id), Some("MenuItem") | Some("MenuSeparator")))
                .collect();
            if index >= 0 && (index as usize) < children.len() {
                let item = children[index as usize];
                if let Some(obj) = engine.object_mut(item) {
                    obj.parent = None;
                }
                if let Some(parent_obj) = engine.object_mut(object) {
                    parent_obj.children.retain(|id| *id != item);
                }
                sync_menu(engine, object);
                return Ok(QmlValue::Object(item));
            }
            Ok(QmlValue::Null)
        });
    });
}

fn sync_tabbar(engine: &mut Engine, tabbar: ObjectId) {
    let tabs: Vec<ObjectId> = engine
        .children(tabbar)
        .iter()
        .copied()
        .filter(|id| engine.type_name(*id) == Some("TabButton"))
        .collect();
    let count = tabs.len() as f64;
    set_if_changed(engine, tabbar, "count", QmlValue::Number(count));
    if tabs.is_empty() {
        set_if_changed(engine, tabbar, "currentItem", QmlValue::Null);
        return;
    }
    let mut index = get_num(engine, tabbar, "currentIndex", 0.0).round() as i64;
    if index < 0 {
        index = 0;
    }
    if index as usize >= tabs.len() {
        index = tabs.len() as i64 - 1;
    }
    set_if_changed(engine, tabbar, "currentIndex", QmlValue::Number(index as f64));
    set_if_changed(engine, tabbar, "currentItem", QmlValue::Object(tabs[index as usize]));
    for (i, tab) in tabs.iter().enumerate() {
        set_if_changed(engine, *tab, "checked", QmlValue::Bool(i as i64 == index));
    }
}

fn install_tabbar_hooks(engine: &mut Engine, registry: Rc<RefCell<ControlsRegistry>>) {
    engine.register_native_factory("TabBar", {
        let registry = registry.clone();
        move |engine, object| {
            registry.borrow_mut().tabbars.push(object);
            let sync = Rc::new(RefCell::new(false));
            {
                let sync = sync.clone();
                engine.register_native_property_listener(object, "currentIndex", move |engine, object, _n, _v| {
                    if *sync.borrow() {
                        return;
                    }
                    *sync.borrow_mut() = true;
                    sync_tabbar(engine, object);
                    *sync.borrow_mut() = false;
                });
            }
            engine.register_native_method(object, "itemAt", |engine, object, args| {
                let index = args.first().map(|v| num(Some(v), -1.0)).unwrap_or(-1.0).round() as i64;
                let tabs: Vec<ObjectId> = engine
                    .children(object)
                    .iter()
                    .copied()
                    .filter(|id| engine.type_name(*id) == Some("TabButton"))
                    .collect();
                if index >= 0 && (index as usize) < tabs.len() {
                    return Ok(QmlValue::Object(tabs[index as usize]));
                }
                Ok(QmlValue::Null)
            });
            engine.register_native_method(object, "removeItem", |engine, object, args| {
                if let Some(item) = args.first().and_then(QmlValue::as_object) {
                    if engine.parent(item) == Some(object) {
                        engine.destroy_object(item);
                    }
                }
                sync_tabbar(engine, object);
                Ok(QmlValue::Undefined)
            });
            engine.register_native_method(object, "takeItem", |engine, object, args| {
                let index = args.first().map(|v| num(Some(v), -1.0)).unwrap_or(-1.0).round() as i64;
                let tabs: Vec<ObjectId> = engine
                    .children(object)
                    .iter()
                    .copied()
                    .filter(|id| engine.type_name(*id) == Some("TabButton"))
                    .collect();
                if index >= 0 && (index as usize) < tabs.len() {
                    let item = tabs[index as usize];
                    if let Some(obj) = engine.object_mut(item) {
                        obj.parent = None;
                    }
                    if let Some(parent_obj) = engine.object_mut(object) {
                        parent_obj.children.retain(|id| *id != item);
                    }
                    sync_tabbar(engine, object);
                    return Ok(QmlValue::Object(item));
                }
                Ok(QmlValue::Null)
            });
        }
    });
}

fn model_entry(engine: &mut Engine, item: &QmlValue, text_role: &str, value_role: &str) -> (String, QmlValue) {
    match item {
        QmlValue::String(s) => (s.clone(), QmlValue::String(s.clone())),
        QmlValue::Number(n) => (format!("{n}"), QmlValue::Number(*n)),
        QmlValue::Map(map) => {
            let text = map
                .get(text_role)
                .or_else(|| map.get("text"))
                .or_else(|| map.get("modelData"))
                .map(|v| v.to_js_string())
                .unwrap_or_default();
            let value = if !value_role.is_empty() {
                map.get(value_role).cloned().unwrap_or_else(|| QmlValue::String(text.clone()))
            } else {
                map.get("value").cloned().unwrap_or_else(|| QmlValue::String(text.clone()))
            };
            (text, value)
        }
        QmlValue::Object(id) => {
            let id = *id;
            let type_name = engine.type_name(id).unwrap_or("").to_string();
            if type_name == "ListModel" {
                let text = if has_prop(engine, id, text_role) {
                    engine.get_property(id, text_role).ok().map(|v| v.to_js_string()).unwrap_or_default()
                } else {
                    engine
                        .invoke(id, "getProperty", vec![QmlValue::Number(0.0), QmlValue::String(text_role.into())])
                        .ok()
                        .map(|v| v.to_js_string())
                        .unwrap_or_default()
                };
                let value = if value_role.is_empty() {
                    QmlValue::String(text.clone())
                } else {
                    engine
                        .invoke(id, "getProperty", vec![QmlValue::Number(0.0), QmlValue::String(value_role.into())])
                        .ok()
                        .unwrap_or_else(|| QmlValue::String(text.clone()))
                };
                (text, value)
            } else {
                let text = engine
                    .get_property(id, text_role)
                    .or_else(|_| engine.get_property(id, "text"))
                    .or_else(|_| engine.get_property(id, "modelData"))
                    .map(|v| v.to_js_string())
                    .unwrap_or_default();
                let value = if value_role.is_empty() {
                    QmlValue::String(text.clone())
                } else {
                    engine.get_property(id, value_role).unwrap_or_else(|_| QmlValue::String(text.clone()))
                };
                (text, value)
            }
        }
        _ => (String::new(), QmlValue::Undefined),
    }
}

fn combo_model_len(engine: &mut Engine, model: &QmlValue) -> usize {
    match model {
        QmlValue::Array(items) => items.len(),
        QmlValue::String(s) => s.chars().count(),
        QmlValue::Number(n) if *n > 0.0 => *n as usize,
        QmlValue::Object(id) => {
            let id = *id;
            match engine.type_name(id) {
                Some("ListModel") => get_num(engine, id, "count", 0.0).max(0.0) as usize,
                Some("ScriptModel") | Some("ObjectModel") => {
                    match engine.get_property(id, "values").or_else(|_| engine.get_property(id, "model")) {
                        Ok(QmlValue::Array(items)) => items.len(),
                        _ => 0,
                    }
                }
                _ => {
                    if has_prop(engine, id, "count") {
                        get_num(engine, id, "count", 0.0).max(0.0) as usize
                    } else if has_prop(engine, id, "values") {
                        match engine.get_property(id, "values") {
                            Ok(QmlValue::Array(items)) => items.len(),
                            _ => 0,
                        }
                    } else {
                        0
                    }
                }
            }
        }
        _ => 0,
    }
}

fn combo_entries(engine: &mut Engine, object: ObjectId) -> Vec<(String, QmlValue)> {
    let model = engine.get_property(object, "model").unwrap_or(QmlValue::Undefined);
    let text_role = get_string(engine, object, "textRole");
    let value_role = get_string(engine, object, "valueRole");
    let mut entries = Vec::new();
    match model {
        QmlValue::Array(items) => {
            for item in items {
                entries.push(model_entry(engine, &item, &text_role, &value_role));
            }
        }
        QmlValue::String(s) => {
            for ch in s.chars() {
                entries.push((ch.to_string(), QmlValue::String(ch.to_string())));
            }
        }
        QmlValue::Number(n) if n > 0.0 => {
            for i in 0..(n as usize) {
                entries.push((i.to_string(), QmlValue::Number(i as f64)));
            }
        }
        QmlValue::Object(id) => {
            let id = id;
            let type_name = engine.type_name(id).unwrap_or("").to_string();
            let len = combo_model_len(engine, &QmlValue::Object(id));
            for i in 0..len {
                if type_name == "ListModel" {
                    let map = engine
                        .invoke(id, "get", vec![QmlValue::Number(i as f64)])
                        .unwrap_or(QmlValue::Undefined);
                    entries.push(model_entry(engine, &map, &text_role, &value_role));
                } else if type_name == "ObjectModel" || type_name == "ScriptModel" {
                    let items = match engine.get_property(id, "values").or_else(|_| engine.get_property(id, "model")) {
                        Ok(QmlValue::Array(items)) => items,
                        _ => Vec::new(),
                    };
                    if let Some(item) = items.get(i) {
                        entries.push(model_entry(engine, item, &text_role, &value_role));
                    }
                } else if let Ok(QmlValue::Array(items)) = engine.get_property(id, "model") {
                    if let Some(item) = items.get(i) {
                        entries.push(model_entry(engine, item, &text_role, &value_role));
                    }
                }
            }
        }
        _ => {}
    }
    entries
}

fn sync_combo(engine: &mut Engine, combo: ObjectId) {
    let entries = combo_entries(engine, combo);
    let count = entries.len() as f64;
    set_if_changed(engine, combo, "count", QmlValue::Number(count));
    let mut index = get_num(engine, combo, "currentIndex", 0.0).round() as i64;
    if entries.is_empty() {
        index = -1;
    } else if index < 0 {
        index = 0;
    } else if index as usize >= entries.len() {
        index = entries.len() as i64 - 1;
    }
    set_if_changed(engine, combo, "currentIndex", QmlValue::Number(index as f64));
    if index >= 0 && (index as usize) < entries.len() {
        let (text, value) = entries[index as usize].clone();
        set_if_changed(engine, combo, "currentText", QmlValue::String(text.clone()));
        set_if_changed(engine, combo, "displayText", QmlValue::String(text));
        set_if_changed(engine, combo, "currentValue", value);
    } else {
        set_if_changed(engine, combo, "currentText", QmlValue::String(String::new()));
        set_if_changed(engine, combo, "displayText", QmlValue::String(String::new()));
    }
}

fn install_combo_hooks(engine: &mut Engine, registry: Rc<RefCell<ControlsRegistry>>) {
    engine.register_native_factory("ComboBox", {
        let registry = registry.clone();
        move |engine, object| {
            registry.borrow_mut().combos.push(object);
            let sync = Rc::new(RefCell::new(false));
            for prop in ["model", "textRole", "valueRole", "currentIndex", "editable", "currentText"] {
                let sync = sync.clone();
                engine.register_native_property_listener(object, prop, move |engine, object, name, _value| {
                    if *sync.borrow() {
                        return;
                    }
                    if name == "currentText" && get_bool(engine, object, "editable", false) {
                        let text = get_string(engine, object, "currentText");
                        if *sync.borrow() == false {
                            *sync.borrow_mut() = true;
                            set_if_changed(engine, object, "displayText", QmlValue::String(text));
                            *sync.borrow_mut() = false;
                        }
                        return;
                    }
                    *sync.borrow_mut() = true;
                    sync_combo(engine, object);
                    *sync.borrow_mut() = false;
                });
            }
            engine.register_native_method(object, "indexOf", |engine, object, args| {
                let target = args.first().map(|v| string(Some(v))).unwrap_or_default();
                let entries = combo_entries(engine, object);
                let idx = entries.iter().position(|(t, _)| *t == target).map(|i| i as f64).unwrap_or(-1.0);
                Ok(QmlValue::Number(idx))
            });
            engine.register_native_method(object, "textAt", |engine, object, args| {
                let index = args.first().map(|v| num(Some(v), -1.0)).unwrap_or(-1.0).round() as i64;
                let entries = combo_entries(engine, object);
                if index >= 0 && (index as usize) < entries.len() {
                    return Ok(QmlValue::String(entries[index as usize].0.clone()));
                }
                Ok(QmlValue::String(String::new()))
            });
            engine.register_native_method(object, "find", |engine, object, args| {
                let target = args.first().map(|v| string(Some(v))).unwrap_or_default();
                let entries = combo_entries(engine, object);
                let idx = entries.iter().position(|(t, _)| *t == target).map(|i| i as f64).unwrap_or(-1.0);
                Ok(QmlValue::Number(idx))
            });
            engine.register_native_method(object, "select", |engine, object, args| {
                let index = args.first().map(|v| num(Some(v), 0.0)).unwrap_or(0.0);
                let _ = engine.set_property(object, "currentIndex", QmlValue::Number(index));
                emit_now(engine, object, "activated", vec![QmlValue::Number(index)]);
                Ok(QmlValue::Undefined)
            });
            engine.register_native_method(object, "setCurrentIndex", |engine, object, args| {
                let index = args.first().map(|v| num(Some(v), 0.0)).unwrap_or(0.0);
                let _ = engine.set_property(object, "currentIndex", QmlValue::Number(index));
                Ok(QmlValue::Undefined)
            });
            engine.register_native_method(object, "selectAll", |_e, _o, _a| Ok(QmlValue::Undefined));
            engine.register_native_method(object, "incrementCurrentIndex", |engine, object, _args| {
                let idx = get_num(engine, object, "currentIndex", 0.0);
                let count = get_num(engine, object, "count", 0.0);
                if count > 0.0 {
                    let _ = engine.set_property(object, "currentIndex", QmlValue::Number((idx + 1.0).min(count - 1.0)));
                }
                Ok(QmlValue::Undefined)
            });
            engine.register_native_method(object, "decrementCurrentIndex", |engine, object, _args| {
                let idx = get_num(engine, object, "currentIndex", 0.0);
                let _ = engine.set_property(object, "currentIndex", QmlValue::Number((idx - 1.0).max(0.0)));
                Ok(QmlValue::Undefined)
            });
        }
    });
}

fn install_stackview_hooks(engine: &mut Engine) {
    engine.register_native_factory("StackView", |engine, object| {
        let stack: Rc<RefCell<Vec<QmlValue>>> = Rc::new(RefCell::new(Vec::new()));
        let sync = Rc::new(RefCell::new(false));
        {
            let stack = stack.clone();
            let sync = sync.clone();
            engine.register_native_property_listener(object, "initialItem", move |engine, object, _n, value| {
                if *sync.borrow() {
                    return;
                }
                if !matches!(value, QmlValue::Undefined | QmlValue::Null) {
                    *sync.borrow_mut() = true;
                    stack.borrow_mut().clear();
                    stack.borrow_mut().push(value.clone());
                    set_if_changed(engine, object, "currentItem", value.clone());
                    set_if_changed(engine, object, "depth", QmlValue::Number(1.0));
                    *sync.borrow_mut() = false;
                }
            });
        }
        let stack_push = stack.clone();
        engine.register_native_method(object, "push", move |engine, object, args| {
            let Some(item) = args.first().cloned() else {
                return Ok(QmlValue::Null);
            };
            let created = if let QmlValue::Object(id) = &item {
                if engine.type_name(*id) == Some("Component") {
                    engine
                        .invoke(*id, "createObject", vec![QmlValue::Object(object)])
                        .unwrap_or(item.clone())
                } else {
                    item.clone()
                }
            } else {
                item.clone()
            };
            if let (QmlValue::Object(id), Some(QmlValue::Map(map))) = (&created, args.get(1)) {
                for (key, value) in map {
                    let _ = engine.set_property(*id, key, value.clone());
                }
            }
            stack_push.borrow_mut().push(created.clone());
            let depth = stack_push.borrow().len() as f64;
            set_if_changed(engine, object, "currentItem", created.clone());
            set_if_changed(engine, object, "depth", QmlValue::Number(depth));
            emit_now(engine, object, "pushed", Vec::new());
            Ok(created)
        });
        let stack_pop = stack.clone();
        engine.register_native_method(object, "pop", move |engine, object, args| {
            let target = args.first().cloned();
            let popped = if let Some(target) = target {
                let mut stack = stack_pop.borrow_mut();
                let mut last = QmlValue::Null;
                while !stack.is_empty() {
                    let top = stack.pop().unwrap();
                    last = top.clone();
                    if top == target {
                        break;
                    }
                }
                last
            } else {
                stack_pop.borrow_mut().pop().unwrap_or(QmlValue::Null)
            };
            let depth = stack_pop.borrow().len() as f64;
            let current = stack_pop.borrow().last().cloned().unwrap_or(QmlValue::Null);
            set_if_changed(engine, object, "currentItem", current);
            set_if_changed(engine, object, "depth", QmlValue::Number(depth));
            if depth <= 0.5 {
                emit_now(engine, object, "emptied", Vec::new());
            }
            emit_now(engine, object, "popped", Vec::new());
            Ok(popped)
        });
        let stack_replace = stack.clone();
        engine.register_native_method(object, "replace", move |engine, object, args| {
            let Some(item) = args.first().cloned() else {
                return Ok(QmlValue::Undefined);
            };
            let created = if let QmlValue::Object(id) = &item {
                if engine.type_name(*id) == Some("Component") {
                    engine
                        .invoke(*id, "createObject", vec![QmlValue::Object(object)])
                        .unwrap_or(item.clone())
                } else {
                    item.clone()
                }
            } else {
                item.clone()
            };
            let mut stack = stack_replace.borrow_mut();
            if stack.is_empty() {
                stack.push(created.clone());
            } else {
                let len = stack.len();
                stack[len - 1] = created.clone();
            }
            set_if_changed(engine, object, "currentItem", created);
            set_if_changed(engine, object, "depth", QmlValue::Number(stack.len() as f64));
            emit_now(engine, object, "replaced", Vec::new());
            Ok(QmlValue::Undefined)
        });
        let stack_clear = stack.clone();
        engine.register_native_method(object, "clear", move |engine, object, _args| {
            stack_clear.borrow_mut().clear();
            set_if_changed(engine, object, "currentItem", QmlValue::Null);
            set_if_changed(engine, object, "depth", QmlValue::Number(0.0));
            Ok(QmlValue::Undefined)
        });
        engine.register_native_method(object, "find", |_engine, _object, _args| Ok(QmlValue::Number(-1.0)));
    });
}

fn install_extra_control_hooks(engine: &mut Engine) {
    // Buttons / delegates / action / tab buttons.
    for type_name in [
        "Button", "ToolButton", "CheckBox", "RadioButton", "Switch", "ItemDelegate",
        "TabButton", "CheckDelegate", "RadioDelegate", "SwitchDelegate", "SwipeDelegate",
        "RoundButton", "DelayButton", "AbstractButton", "DialogButton",
    ] {
        install_button_hooks(engine, type_name);
    }
    // MenuItem-like delegates support click/toggle.
    for type_name in ["CheckDelegate", "RadioDelegate", "SwitchDelegate", "SwipeDelegate", "DelayButton"] {
        engine.register_native_factory(type_name, |engine, object| {
            engine.register_native_method(object, "click", |engine, object, _args| {
                let _ = engine.invoke(object, "toggle", Vec::new());
                emit_now(engine, object, "pressed", Vec::new());
                emit_now(engine, object, "released", Vec::new());
                emit_now(engine, object, "clicked", Vec::new());
                Ok(QmlValue::Undefined)
            });
            engine.register_native_method(object, "toggle", |engine, object, _args| {
                if get_bool(engine, object, "checkable", false) {
                    let next = !get_bool(engine, object, "checked", false);
                    let _ = engine.set_property(object, "checked", QmlValue::Bool(next));
                    emit_now(engine, object, "toggled", Vec::new());
                }
                Ok(QmlValue::Undefined)
            });
        });
    }
    engine.register_native_factory("DialogButton", |engine, object| {
        engine.register_native_method(object, "click", |engine, object, _args| {
            emit_now(engine, object, "clicked", Vec::new());
            Ok(QmlValue::Undefined)
        });
    });
    engine.register_native_factory("Action", |engine, object| {
        engine.register_native_method(object, "trigger", |engine, object, _args| {
            if !get_bool(engine, object, "enabled", true) || !get_bool(engine, object, "visible", true) {
                return Ok(QmlValue::Undefined);
            }
            if get_bool(engine, object, "checkable", false) {
                let next = !get_bool(engine, object, "checked", false);
                let _ = engine.set_property(object, "checked", QmlValue::Bool(next));
                emit_now(engine, object, "toggled", Vec::new());
            }
            emit_now(engine, object, "triggered", Vec::new());
            Ok(QmlValue::Undefined)
        });
        engine.register_native_method(object, "toggle", |engine, object, _args| {
            if get_bool(engine, object, "checkable", false) {
                let next = !get_bool(engine, object, "checked", false);
                let _ = engine.set_property(object, "checked", QmlValue::Bool(next));
                emit_now(engine, object, "toggled", Vec::new());
            }
            Ok(QmlValue::Undefined)
        });
    });
    // Drawer/ToolTip already have popup hooks; add simple open/opened sync.
    engine.register_native_factory("ScrollBar", |engine, object| {
        engine.register_native_method(object, "increase", |engine, object, _args| {
            let position = get_num(engine, object, "position", 0.0);
            let size = get_num(engine, object, "size", 0.0);
            let max = (1.0 - size).max(0.0);
            let _ = engine.set_property(object, "position", QmlValue::Number((position + 0.1).min(max)));
            Ok(QmlValue::Undefined)
        });
        engine.register_native_method(object, "decrease", |engine, object, _args| {
            let position = get_num(engine, object, "position", 0.0);
            let _ = engine.set_property(object, "position", QmlValue::Number((position - 0.1).max(0.0)));
            Ok(QmlValue::Undefined)
        });
    });
    for type_name in [
        "Control", "Label", "Button", "ToolButton", "CheckBox", "RadioButton", "Switch",
        "ItemDelegate", "Slider", "ProgressBar", "BusyIndicator", "TextField", "TextArea",
        "ScrollView", "ScrollBar", "Menu", "ComboBox", "TabBar", "TabButton", "Popup",
        "Dialog", "Page", "Pane", "Frame", "ScrollablePage", "ToolBar", "PageIndicator",
        "ApplicationHeader", "Header", "Footer", "Drawer", "ToolTip", "GroupBox",
        "DialogButtonBox", "DialogButton", "SwipeListItem", "BasicListItem",
    ] {
        engine.register_native_factory(type_name, move |engine, object| {
            if has_prop(engine, object, "padding") {
                let sync = Rc::new(RefCell::new(false));
                {
                    let sync = sync.clone();
                    engine.register_native_property_listener(object, "padding", move |engine, object, _n, value| {
                        if *sync.borrow() {
                            return;
                        }
                        *sync.borrow_mut() = true;
                        let pad = value.as_f64().unwrap_or(0.0);
                        for prop in ["leftPadding", "rightPadding", "topPadding", "bottomPadding", "horizontalPadding", "verticalPadding"] {
                            set_if_changed(engine, object, prop, QmlValue::Number(pad));
                        }
                        *sync.borrow_mut() = false;
                    });
                }
                for side in ["leftPadding", "rightPadding", "topPadding", "bottomPadding"] {
                    let sync = sync.clone();
                    engine.register_native_property_listener(object, side, move |engine, object, _n, _v| {
                        if *sync.borrow() {
                            return;
                        }
                        *sync.borrow_mut() = true;
                        let left = get_num(engine, object, "leftPadding", 0.0);
                        let right = get_num(engine, object, "rightPadding", 0.0);
                        let top = get_num(engine, object, "topPadding", 0.0);
                        let bottom = get_num(engine, object, "bottomPadding", 0.0);
                        set_if_changed(engine, object, "horizontalPadding", QmlValue::Number(left + right));
                        set_if_changed(engine, object, "verticalPadding", QmlValue::Number(top + bottom));
                        *sync.borrow_mut() = false;
                    });
                }
            }
        });
    }
    engine.register_native_factory("PageIndicator", |engine, object| {
        engine.register_native_method(object, "setCurrentIndex", |engine, object, args| {
            let index = args.first().map(|v| num(Some(v), 0.0)).unwrap_or(0.0);
            let _ = engine.set_property(object, "currentIndex", QmlValue::Number(index));
            Ok(QmlValue::Undefined)
        });
    });
    engine.register_native_factory("TabBar", |engine, object| {
        engine.register_native_method(object, "addItem", |engine, object, args| {
            if let Some(item) = args.first().and_then(QmlValue::as_object) {
                if engine.parent(item) != Some(object) {
                    if let Some(parent_obj) = engine.object_mut(item) {
                        parent_obj.parent = Some(object);
                    }
                    if let Some(obj) = engine.object_mut(object) {
                        obj.children.push(item);
                    }
                }
                sync_tabbar(engine, object);
            }
            Ok(QmlValue::Undefined)
        });
        engine.register_native_method(object, "insertItem", |engine, object, args| {
            let index = args.first().map(|v| num(Some(v), 0.0)).unwrap_or(0.0).round().max(0.0) as usize;
            if let Some(item) = args.get(1).and_then(QmlValue::as_object) {
                if engine.parent(item) == Some(object) {
                    if let Some(parent_obj) = engine.object_mut(object) {
                        parent_obj.children.retain(|id| *id != item);
                    }
                }
                if let Some(obj) = engine.object_mut(item) {
                    obj.parent = Some(object);
                }
                if let Some(parent_obj) = engine.object_mut(object) {
                    let at = index.min(parent_obj.children.len());
                    parent_obj.children.insert(at, item);
                }
                sync_tabbar(engine, object);
            }
            Ok(QmlValue::Undefined)
        });
    });
}

pub fn install_controls(engine: &mut Engine) {
    register_controls_types(engine);
    install_window_hooks(engine);
    install_button_hooks(engine, "TabButton");
    install_slider_hooks(engine);
    install_progress_hooks(engine);
    install_text_hooks(engine);
    install_popup_hooks(engine);
    let registry = Rc::new(RefCell::new(ControlsRegistry::default()));
    install_menu_hooks(engine, registry.clone());
    install_tabbar_hooks(engine, registry.clone());
    install_combo_hooks(engine, registry.clone());
    install_stackview_hooks(engine);
    install_extra_control_hooks(engine);
    {
        let registry_flush = registry.clone();
        engine.register_native_flush_hook(move |engine| {
            let snapshot = {
                let reg = registry_flush.borrow();
                (reg.menus.clone(), reg.tabbars.clone(), reg.combos.clone())
            };
            for menu in snapshot.0 {
                if engine.object(menu).is_some() {
                    sync_menu(engine, menu);
                }
            }
            for tabbar in snapshot.1 {
                if engine.object(tabbar).is_some() {
                    sync_tabbar(engine, tabbar);
                }
            }
            for combo in snapshot.2 {
                if engine.object(combo).is_some() {
                    sync_combo(engine, combo);
                }
            }
        });
    }
    // Cleanup registry entries on object destruction.
    {
        let registry_destroy = registry.clone();
        engine.register_native_global_destroy_hook(move |_engine, object| {
            let mut reg = registry_destroy.borrow_mut();
            reg.menus.retain(|id| *id != object);
            reg.tabbars.retain(|id| *id != object);
            reg.combos.retain(|id| *id != object);
        });
    }
}
