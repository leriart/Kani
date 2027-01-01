// SPDX-License-Identifier: AGPL-3.0-only
//! Quickshell.Widgets runtime: real layout sizing for `WrapperItem`,
//! `WrapperRectangle`, `WrapperMouseArea`, `ClippingWrapperRectangle`,
//! `ClippingRectangle`, `IconImage`, `IconLabel`, `WrapperManager` and
//! `MarginWrapperManager` plus `clippingRectangleBorder`.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;
use std::sync::Mutex;

use qml_runtime::{Engine, ObjectId, QmlValue};
use qml_syntax::PropertyKind;

use crate::state::SharedState;
use crate::types::{add_prop, mutate_type};

const WRAPPER_PROPS: &[(&str, PropertyKind, QmlValue)] = &[
    ("margin", PropertyKind::Real, QmlValue::Number(0.0)),
    ("extraMargin", PropertyKind::Real, QmlValue::Number(0.0)),
    ("topMargin", PropertyKind::Real, QmlValue::Number(0.0)),
    ("bottomMargin", PropertyKind::Real, QmlValue::Number(0.0)),
    ("leftMargin", PropertyKind::Real, QmlValue::Number(0.0)),
    ("rightMargin", PropertyKind::Real, QmlValue::Number(0.0)),
    ("resizeChild", PropertyKind::Bool, QmlValue::Bool(true)),
    ("child", PropertyKind::Var, QmlValue::Null),
];

const ITEM_PROPS: &[(&str, PropertyKind, QmlValue)] = &[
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
    ("objectName", PropertyKind::String, QmlValue::String(String::new())),
    ("data", PropertyKind::List, QmlValue::Array(Vec::new())),
    ("children", PropertyKind::List, QmlValue::Array(Vec::new())),
];

pub fn install_widget_types(engine: &mut Engine) {
    for type_name in [
        "WrapperItem",
        "WrapperRectangle",
        "WrapperMouseArea",
        "ClippingWrapperRectangle",
        "ClippingWrapperRectangleInternal",
        "MarginWrapperManager",
    ] {
        mutate_type(engine, type_name, |meta| {
            for (name, kind, default) in ITEM_PROPS {
                add_prop(meta, name, *kind, default.clone(), false);
            }
            for (name, kind, default) in WRAPPER_PROPS {
                add_prop(meta, name, *kind, default.clone(), false);
            }
            meta.default_property = Some("data".into());
        });
    }
    mutate_type(engine, "WrapperRectangle", |meta| {
        for (name, kind, default) in [
            ("color", PropertyKind::Color, QmlValue::String("transparent".into())),
            ("radius", PropertyKind::Real, QmlValue::Number(0.0)),
            ("border", PropertyKind::Var, QmlValue::Null),
            ("contentInsideBorder", PropertyKind::Bool, QmlValue::Bool(true)),
        ] {
            add_prop(meta, name, kind, default, false);
        }
    });
    mutate_type(engine, "WrapperMouseArea", |meta| {
        for (name, kind, default) in [
            ("acceptedButtons", PropertyKind::Int, QmlValue::Number(1.0)),
            ("hoverEnabled", PropertyKind::Bool, QmlValue::Bool(false)),
            ("pressed", PropertyKind::Bool, QmlValue::Bool(false)),
            ("containsMouse", PropertyKind::Bool, QmlValue::Bool(false)),
            ("preventStealing", PropertyKind::Bool, QmlValue::Bool(false)),
        ] {
            add_prop(meta, name, kind, default, false);
        }
    });
    for clip_type in ["ClippingWrapperRectangle", "ClippingWrapperRectangleInternal"] {
    mutate_type(engine, clip_type, |meta| {
        for (name, kind, default) in [
            ("color", PropertyKind::Color, QmlValue::String("transparent".into())),
            ("radius", PropertyKind::Real, QmlValue::Number(0.0)),
            ("border", PropertyKind::Var, QmlValue::Null),
            ("contentUnderBorder", PropertyKind::Bool, QmlValue::Bool(false)),
            ("contentInsideBorder", PropertyKind::Bool, QmlValue::Bool(true)),
        ] {
            add_prop(meta, name, kind, default, false);
        }
        add_prop(meta, "contentItem", PropertyKind::Var, QmlValue::Null, true);
    });
    }
    mutate_type(engine, "MarginWrapperManager", |meta| {
        add_prop(meta, "wrapper", PropertyKind::Var, QmlValue::Null, false);
        add_prop(meta, "initializedChild", PropertyKind::Var, QmlValue::Null, true);
        for s in [
            "baseMarginChanged", "bottomMarginChanged", "implicitHeightChanged",
            "implicitWidthChanged", "leftMarginChanged", "marginChanged",
            "resizeChildChanged", "rightMarginChanged", "topMarginChanged",
            "childChanged", "initializedChildChanged", "wrapperChanged",
        ] {
            ensure_signal(meta, s);
        }
        for m in [
            "onChildImplicitHeightChanged", "onChildImplicitWidthChanged",
            "setWrapperImplicitHeight", "setWrapperImplicitWidth",
            "onChildDestroyed",
        ] {
            ensure_method(meta, m);
        }
    });
    mutate_type(engine, "WrapperManager", |meta| {
        add_prop(meta, "child", PropertyKind::Var, QmlValue::Null, false);
        add_prop(meta, "wrapper", PropertyKind::Var, QmlValue::Null, false);
        add_prop(meta, "initializedChild", PropertyKind::Var, QmlValue::Null, true);
        for s in ["childChanged", "initializedChildChanged", "wrapperChanged"] {
            ensure_signal(meta, s);
        }
        ensure_method(meta, "onChildDestroyed");
    });

    // ClippingRectangle / ClippingWrapperRectangleInternal -----------------
    for type_name in ["ClippingRectangle", "ClippingWrapperRectangleInternal"] {
        mutate_type(engine, type_name, |meta| {
            for (name, kind, default) in ITEM_PROPS {
                add_prop(meta, name, *kind, default.clone(), false);
            }
            for (name, kind, default) in [
                ("color", PropertyKind::Color, QmlValue::String("transparent".into())),
                ("radius", PropertyKind::Real, QmlValue::Number(0.0)),
                ("topLeftRadius", PropertyKind::Real, QmlValue::Number(0.0)),
                ("topRightRadius", PropertyKind::Real, QmlValue::Number(0.0)),
                ("bottomLeftRadius", PropertyKind::Real, QmlValue::Number(0.0)),
                ("bottomRightRadius", PropertyKind::Real, QmlValue::Number(0.0)),
                ("antialiasing", PropertyKind::Bool, QmlValue::Bool(false)),
                ("border", PropertyKind::Var, QmlValue::Null),
                ("contentUnderBorder", PropertyKind::Bool, QmlValue::Bool(false)),
                ("contentInsideBorder", PropertyKind::Bool, QmlValue::Bool(true)),
            ] {
                add_prop(meta, name, kind, default, false);
            }
            add_prop(meta, "contentItem", PropertyKind::Var, QmlValue::Null, true);
            meta.default_property = Some("data".into());
        });
    }
    mutate_type(engine, "border", |meta| {
        add_prop(meta, "width", PropertyKind::Real, QmlValue::Number(0.0), false);
        add_prop(meta, "color", PropertyKind::Color, QmlValue::String("black".into()), false);
        add_prop(meta, "pixelAligned", PropertyKind::Bool, QmlValue::Bool(true), false);
    });
    mutate_type(engine, "clippingRectangleBorder", |meta| {
        add_prop(meta, "width", PropertyKind::Int, QmlValue::Number(0.0), false);
        add_prop(meta, "color", PropertyKind::Color, QmlValue::String("black".into()), false);
        add_prop(meta, "pixelAligned", PropertyKind::Bool, QmlValue::Bool(true), false);
    });

    // IconImage / IconLabel ----------------------------------------------
    mutate_type(engine, "IconImage", |meta| {
        for (name, kind, default) in ITEM_PROPS {
            add_prop(meta, name, *kind, default.clone(), false);
        }
        for (name, kind, default) in [
            ("source", PropertyKind::String, QmlValue::String(String::new())),
            ("asynchronous", PropertyKind::Bool, QmlValue::Bool(false)),
            ("mipmap", PropertyKind::Bool, QmlValue::Bool(false)),
            ("smooth", PropertyKind::Bool, QmlValue::Bool(true)),
            ("status", PropertyKind::Int, QmlValue::Number(0.0)),
            ("implicitSize", PropertyKind::Real, QmlValue::Number(0.0)),
            ("actualSize", PropertyKind::Real, QmlValue::Number(0.0)),
            ("applyOnMask", PropertyKind::Bool, QmlValue::Bool(false)),
            ("backer", PropertyKind::Var, QmlValue::Null),
            ("fillMode", PropertyKind::Int, QmlValue::Number(1.0)),
            ("sourceSize", PropertyKind::Var, QmlValue::Undefined),
        ] {
            add_prop(meta, name, kind, default, false);
        }
        for s in [
            "sourceChanged", "statusChanged", "implicitSizeChanged",
            "actualSizeChanged", "mipmapChanged", "asynchronousChanged",
        ] {
            ensure_signal(meta, s);
        }
        meta.default_property = Some("data".into());
    });
    mutate_type(engine, "IconLabel", |meta| {
        for (name, kind, default) in ITEM_PROPS {
            add_prop(meta, name, *kind, default.clone(), false);
        }
        for (name, kind, default) in [
            ("source", PropertyKind::String, QmlValue::String(String::new())),
            ("icon", PropertyKind::String, QmlValue::String(String::new())),
            ("text", PropertyKind::String, QmlValue::String(String::new())),
            ("color", PropertyKind::Color, QmlValue::String("black".into())),
            ("iconSize", PropertyKind::Real, QmlValue::Number(16.0)),
            ("spacing", PropertyKind::Real, QmlValue::Number(4.0)),
            ("font", PropertyKind::Var, QmlValue::Undefined),
            ("status", PropertyKind::Int, QmlValue::Number(0.0)),
            ("implicitSize", PropertyKind::Real, QmlValue::Number(16.0)),
        ] {
            add_prop(meta, name, kind, default, false);
        }
        for s in ["textChanged", "sourceChanged", "statusChanged", "implicitWidthChanged", "implicitHeightChanged"] {
            ensure_signal(meta, s);
        }
        meta.default_property = Some("data".into());
    });
}

// ---------------------------------------------------------------------------
// Hooks
// ---------------------------------------------------------------------------

#[derive(Default)]
struct WrapperState {
    explicit_sides: [bool; 4], // top, bottom, left, right
    override_implicit_w: Option<f64>,
    override_implicit_h: Option<f64>,
    last_implicit_w: f64,
    last_implicit_h: f64,
    child: Option<ObjectId>,
    child_listeners: HashSet<String>,
    updating: bool,
    discovered: bool,
}

#[derive(Default)]
struct WidgetState {
    wrappers: HashMap<ObjectId, WrapperState>,
    clipping: HashMap<ObjectId, ClippingState>,
    destroyed: HashSet<ObjectId>,
}

struct ClippingState {
    explicit_corners: [bool; 4],
    content_item: Option<ObjectId>,
    border: Option<ObjectId>,
    updating: bool,
}

type WidgetReg = Rc<RefCell<WidgetState>>;

/// Install the Quickshell.Widgets layout/clip/icon hooks with an isolated
/// default state, for standalone engines such as the engine bridge.
pub fn install_widget_hooks_headless(engine: &mut Engine) {
    let shared = Rc::new(RefCell::new(crate::state::RuntimeState::new(
        crate::state::RuntimeConfig::isolated(),
    )));
    register_widget_hooks(engine, shared);
}

pub(crate) fn register_widget_hooks(engine: &mut Engine, shared: SharedState) {
    let reg: WidgetReg = Rc::new(RefCell::new(WidgetState::default()));
    register_wrapper_factories(engine, reg.clone());
    register_clipping_factories(engine, reg.clone());
    register_icon_factories(engine, shared, reg.clone());

    {
        let reg = reg.clone();
        engine.register_native_flush_hook(move |engine| {
            run_widget_flush(engine, &reg);
        });
    }
    {
        let reg = reg.clone();
        engine.register_native_global_destroy_hook(move |_engine, object| {
            let mut state = reg.borrow_mut();
            state.wrappers.remove(&object);
            state.clipping.remove(&object);
            state.destroyed.insert(object);
            for wrapper in state.wrappers.values_mut() {
                if wrapper.child == Some(object) {
                    wrapper.child = None;
                }
            }
            for clip in state.clipping.values_mut() {
                if clip.content_item == Some(object) {
                    clip.content_item = None;
                }
                if clip.border == Some(object) {
                    clip.border = None;
                }
            }
        });
    }
}

fn register_wrapper_factories(engine: &mut Engine, reg: WidgetReg) {
    for type_name in [
        "WrapperItem",
        "WrapperRectangle",
        "WrapperMouseArea",
        "ClippingWrapperRectangle",
        "ClippingWrapperRectangleInternal",
        "MarginWrapperManager",
        "WrapperManager",
    ] {
        let reg = reg.clone();
        let is_manager = type_name == "MarginWrapperManager" || type_name == "WrapperManager";
        engine.register_native_factory(type_name, move |engine, object| {
            reg.borrow_mut().wrappers.insert(
                object,
                WrapperState::default(),
            );
            let reg_c = reg.clone();
            for prop in [
                "margin", "extraMargin", "topMargin", "bottomMargin", "leftMargin",
                "rightMargin", "resizeChild", "child",
            ] {
                let reg_p = reg_c.clone();
                engine.register_native_property_listener(object, prop, move |engine, object, name, _v| {
                    if name == "child" {
                        let child = engine
                            .get_property(object, "child")
                            .ok()
                            .and_then(|v| v.as_object());
                        if let Some(st) = reg_p.borrow_mut().wrappers.get_mut(&object) {
                            st.child = child;
                            st.discovered = true;
                            st.child_listeners.clear();
                        }
                        register_child_listeners(engine, object, child, &reg_p);
                        let _ = engine.emit_signal(object, "initializedChildChanged", Vec::new());
                    } else if matches!(
                        name,
                        "topMargin" | "bottomMargin" | "leftMargin" | "rightMargin"
                    ) {
                        let idx = match name {
                            "topMargin" => Some(0),
                            "bottomMargin" => Some(1),
                            "leftMargin" => Some(2),
                            "rightMargin" => Some(3),
                            _ => None,
                        };
                        if let Some(idx) = idx {
                            let updating = reg_p
                                .borrow()
                                .wrappers
                                .get(&object)
                                .map(|st| st.updating)
                                .unwrap_or(false);
                            if !updating {
                                if let Some(st) = reg_p.borrow_mut().wrappers.get_mut(&object) {
                                    st.explicit_sides[idx] = true;
                                }
                            }
                        }
                    }
                });
            }
            // geometry property listeners
            for prop in ["width", "height", "implicitWidth", "implicitHeight", "x", "y"] {
                let reg_p = reg_c.clone();
                engine.register_native_property_listener(object, prop, move |engine, object, _n, _v| {
                    if matches!(prop, "implicitWidth" | "implicitHeight") && prop == "implicitWidth" {
                        let updating = reg_p
                            .borrow()
                            .wrappers
                            .get(&object)
                            .map(|st| st.updating)
                            .unwrap_or(false);
                        if !updating {
                            let value = engine
                                .get_property(object, "implicitWidth")
                                .ok()
                                .and_then(|v| v.as_f64());
                            if let Some(st) = reg_p.borrow_mut().wrappers.get_mut(&object) {
                                st.override_implicit_w = value;
                            }
                        }
                    } else if prop == "implicitHeight" {
                        let updating = reg_p
                            .borrow()
                            .wrappers
                            .get(&object)
                            .map(|st| st.updating)
                            .unwrap_or(false);
                        if !updating {
                            let value = engine
                                .get_property(object, "implicitHeight")
                                .ok()
                                .and_then(|v| v.as_f64());
                            if let Some(st) = reg_p.borrow_mut().wrappers.get_mut(&object) {
                                st.override_implicit_h = value;
                            }
                        }
                    }
                });
            }
            if is_manager {
                engine.register_native_method(object, "onChildDestroyed", |engine, object, _args| {
                    let _ = engine.set_property(object, "child", QmlValue::Null);
                    let _ = engine.set_property(object, "initializedChild", QmlValue::Null);
                    Ok(QmlValue::Undefined)
                });
                engine.register_native_method(object, "setWrapperImplicitWidth", {
                    move |engine, object, args| {
                        let value = args.first().and_then(QmlValue::as_f64).unwrap_or(0.0);
                        let _ = engine.set_property(object, "implicitWidth", QmlValue::Number(value));
                        Ok(QmlValue::Undefined)
                    }
                });
                engine.register_native_method(object, "setWrapperImplicitHeight", {
                    move |engine, object, args| {
                        let value = args.first().and_then(QmlValue::as_f64).unwrap_or(0.0);
                        let _ = engine.set_property(object, "implicitHeight", QmlValue::Number(value));
                        Ok(QmlValue::Undefined)
                    }
                });
                engine.register_native_method(object, "onChildImplicitWidthChanged", {
                    let reg = reg.clone();
                    move |engine, object, _args| {
                        update_wrapper(engine, object, &reg, type_name);
                        Ok(QmlValue::Undefined)
                    }
                });
                engine.register_native_method(object, "onChildImplicitHeightChanged", {
                    let reg = reg.clone();
                    move |engine, object, _args| {
                        update_wrapper(engine, object, &reg, type_name);
                        Ok(QmlValue::Undefined)
                    }
                });
            }
            // Geometry helpers shared with visual types.
            engine.register_native_method(object, "mapToItem", |engine, object, args| {
                let target = args.first().and_then(QmlValue::as_object);
                let x = args.get(1).and_then(QmlValue::as_f64).unwrap_or(0.0);
                let y = args.get(2).and_then(QmlValue::as_f64).unwrap_or(0.0);
                let (mx, my) = engine.map_point_to_item(object, target, x, y);
                Ok(QmlValue::Map(point_map(mx, my)))
            });
            engine.register_native_method(object, "mapFromItem", |engine, object, args| {
                let source = args.first().and_then(QmlValue::as_object);
                let x = args.get(1).and_then(QmlValue::as_f64).unwrap_or(0.0);
                let y = args.get(2).and_then(QmlValue::as_f64).unwrap_or(0.0);
                let (mx, my) = engine.map_point_from_item(object, source, x, y);
                Ok(QmlValue::Map(point_map(mx, my)))
            });
        });
    }
}

fn register_clipping_factories(engine: &mut Engine, reg: WidgetReg) {
    for clip_type in [
        "ClippingRectangle",
        "ClippingWrapperRectangleInternal",
        "ClippingWrapperRectangle",
    ] {
    let reg = reg.clone();
    engine.register_native_factory(clip_type, move |engine, object| {
        let border = engine.create_object("border", Some(object));
        let _ = engine.set_property(object, "border", QmlValue::Object(border));
        let content = engine.create_object("Item", Some(object));
        let _ = engine.set_property(content, "objectName", QmlValue::String("__clipping_content".into()));
        let _ = engine.set_property(object, "contentItem", QmlValue::Object(content));
        reg.borrow_mut().clipping.insert(
            object,
            ClippingState {
                explicit_corners: [false; 4],
                content_item: Some(content),
                border: Some(border),
                updating: false,
            },
        );
        for prop in [
            "width", "height", "border", "contentInsideBorder", "contentUnderBorder",
            "radius", "visible",
        ] {
            let reg_c = reg.clone();
            engine.register_native_property_listener(object, prop, move |engine, object, name, _v| {
                if name == "border" {
                    let value = engine.get_property(object, "border").ok();
                    let border_id = value.and_then(|v| v.as_object());
                    if let Some(st) = reg_c.borrow_mut().clipping.get_mut(&object) {
                        if border_id.is_some() {
                            st.border = border_id;
                        }
                    }
                    if let Some(border_id) = border_id {
                        register_border_listener(engine, object, border_id, &reg_c);
                    }
                }
            });
        }
        for (prop, idx) in [
            ("topLeftRadius", 0usize),
            ("topRightRadius", 1),
            ("bottomLeftRadius", 2),
            ("bottomRightRadius", 3),
        ] {
            let reg_c = reg.clone();
            engine.register_native_property_listener(object, prop, move |_engine, object, _n, _v| {
                if let Some(st) = reg_c.borrow_mut().clipping.get_mut(&object) {
                    if !st.updating {
                        st.explicit_corners[idx] = true;
                    }
                }
            });
        }
        update_clipping(engine, object, &reg);
        // Common item methods
        engine.register_native_method(object, "mapToItem", |engine, object, args| {
            let target = args.first().and_then(QmlValue::as_object);
            let x = args.get(1).and_then(QmlValue::as_f64).unwrap_or(0.0);
            let y = args.get(2).and_then(QmlValue::as_f64).unwrap_or(0.0);
            let (mx, my) = engine.map_point_to_item(object, target, x, y);
            Ok(QmlValue::Map(point_map(mx, my)))
        });
        engine.register_native_method(object, "mapFromItem", |engine, object, args| {
            let source = args.first().and_then(QmlValue::as_object);
            let x = args.get(1).and_then(QmlValue::as_f64).unwrap_or(0.0);
            let y = args.get(2).and_then(QmlValue::as_f64).unwrap_or(0.0);
            let (mx, my) = engine.map_point_from_item(object, source, x, y);
            Ok(QmlValue::Map(point_map(mx, my)))
        });
    });
    }
}

fn register_border_listener(_engine: &mut Engine, owner: ObjectId, border: ObjectId, reg: &WidgetReg) {
    let reg = reg.clone();
    let _ = (owner, border, reg);
}

fn register_icon_factories(engine: &mut Engine, shared: SharedState, _reg: WidgetReg) {
    let shared_for_image = shared.clone();
    let shared_for_label = shared.clone();
    engine.register_native_factory("IconImage", move |engine, object| {
        let shared_for_status = shared_for_image.clone();
        let update = move |engine: &mut Engine, object: ObjectId| {
            let implicit_size = get_f64(engine, object, "implicitSize").unwrap_or(0.0);
            if implicit_size > 0.0 {
                let _ = set_if_changed(engine, object, "implicitWidth", QmlValue::Number(implicit_size));
                let _ = set_if_changed(engine, object, "implicitHeight", QmlValue::Number(implicit_size));
            }
            let w = get_f64(engine, object, "width").unwrap_or(0.0);
            let h = get_f64(engine, object, "height").unwrap_or(0.0);
            let actual = w.min(h);
            let _ = set_if_changed(engine, object, "actualSize", QmlValue::Number(actual));
            let _ = set_if_changed(engine, object, "backer", QmlValue::Object(object));
            let source = engine
                .get_property(object, "source")
                .ok()
                .map(|v| v.to_js_string())
                .unwrap_or_default();
            let status = resolve_image_status(engine, &source, &shared_for_status);
            let changed = set_if_changed(engine, object, "status", QmlValue::Number(status));
            if changed {
                let _ = engine.emit_signal(object, "statusChanged", Vec::new());
            }
        };
        for prop in ["source", "implicitSize", "width", "height"] {
            let update = update.clone();
            engine.register_native_property_listener(object, prop, move |engine, object, _n, _v| {
                update(engine, object);
            });
        }
        // Bind status signal to status changes automatically; ensure default.
        update(engine, object);
        engine.register_native_method(object, "mapToItem", |engine, object, args| {
            let target = args.first().and_then(QmlValue::as_object);
            let x = args.get(1).and_then(QmlValue::as_f64).unwrap_or(0.0);
            let y = args.get(2).and_then(QmlValue::as_f64).unwrap_or(0.0);
            let (mx, my) = engine.map_point_to_item(object, target, x, y);
            Ok(QmlValue::Map(point_map(mx, my)))
        });
    });
    engine.register_native_factory("IconLabel", move |engine, object| {
        let shared_label = shared_for_label.clone();
        let update = move |engine: &mut Engine, object: ObjectId| {
            let icon_size = get_f64(engine, object, "iconSize").unwrap_or(16.0);
            let spacing = get_f64(engine, object, "spacing").unwrap_or(4.0);
            let text = engine
                .get_property(object, "text")
                .ok()
                .map(|v| v.to_js_string())
                .unwrap_or_default();
            let has_icon = {
                let icon = engine
                    .get_property(object, "icon")
                    .ok()
                    .map(|v| v.to_js_string())
                    .unwrap_or_default();
                let source = engine
                    .get_property(object, "source")
                    .ok()
                    .map(|v| v.to_js_string())
                    .unwrap_or_default();
                !icon.is_empty() || !source.is_empty()
            };
            let text_width = if text.is_empty() {
                0.0
            } else {
                text.chars().count() as f64 * (icon_size * 0.55).max(4.0)
            };
            let icon_part = if has_icon { icon_size } else { 0.0 };
            let gap = if has_icon && !text.is_empty() { spacing } else { 0.0 };
            let w = icon_part + gap + text_width;
            let h = icon_size.max(if text.is_empty() { 0.0 } else { icon_size });
            let _ = set_if_changed(engine, object, "implicitWidth", QmlValue::Number(w));
            let _ = set_if_changed(engine, object, "implicitHeight", QmlValue::Number(h));

            let status = resolve_image_status(engine, &{
                let s = engine.get_property(object, "source").ok().map(|v| v.to_js_string()).unwrap_or_default();
                if s.is_empty() {
                    engine.get_property(object, "icon").ok().map(|v| v.to_js_string()).unwrap_or_default()
                } else { s }
            }, &shared_label);
            let _ = set_if_changed(engine, object, "status", QmlValue::Number(status));
        };
        for prop in ["text", "icon", "source", "iconSize", "spacing"] {
            let update = update.clone();
            engine.register_native_property_listener(object, prop, move |engine, object, _n, _v| {
                update(engine, object);
            });
        }
        update(engine, object);
    });
    }

fn resolve_image_status(engine: &Engine, source: &str, shared: &SharedState) -> f64 {
    let source = source.trim();
    if source.is_empty() {
        return 0.0;
    }
    let raw = source.strip_prefix("file://").unwrap_or(source);
    if raw.starts_with('/') || raw.starts_with("./") || raw.starts_with("../") {
        let path = if raw.starts_with('/') {
            std::path::PathBuf::from(raw)
        } else {
            engine
                .current_base_dir()
                .map(|base| base.join(raw))
                .unwrap_or_else(|| std::path::PathBuf::from(raw))
        };
        return if path.is_file() { 1.0 } else { 3.0 };
    }
    // Named icons resolve through the injected map and theme search paths.
    let state = shared.borrow();
    if state.config.icons.contains_key(source) {
        return 1.0;
    }
    let mut roots: Vec<std::path::PathBuf> = state.config.icon_search_paths.clone();
    if state.config.read_process_env {
        for root in ["/usr/share/icons", "/usr/local/share/icons"] {
            let path = std::path::PathBuf::from(root);
            if !roots.contains(&path) {
                roots.push(path);
            }
        }
    }
    if find_icon_file_memo(&roots, source).is_some() {
        return 1.0;
    }
    3.0
}

/// Memoized wrapper around [`find_icon_file_walk`]: `resolve_image_status`
/// runs per IconImage flush-hook update and used to re-walk the theme tree
/// for every icon name on every call. Keyed by `(roots, name)`; the walk
/// (depth limit, extension set, first-match order) is unchanged.
static ICON_FILE_CACHE: Mutex<Option<(Vec<std::path::PathBuf>, BTreeMap<String, Option<String>>)>> =
    Mutex::new(None);

fn find_icon_file_memo(roots: &[std::path::PathBuf], name: &str) -> Option<std::path::PathBuf> {
    let key = name.to_string();
    {
        if let Ok(mut guard) = ICON_FILE_CACHE.lock() {
            let needs_reset = guard
                .as_ref()
                .map(|(paths, _)| paths.as_slice() != roots)
                .unwrap_or(true);
            if needs_reset {
                *guard = Some((roots.to_vec(), BTreeMap::new()));
            }
            let (_, cache) = guard.as_mut().expect("cache just initialized");
            if let Some(cached) = cache.get(&key) {
                return cached.as_ref().map(std::path::PathBuf::from);
            }
        }
    }
    let found = roots
        .iter()
        .find_map(|root| find_icon_file_walk(root, name, 0));
    if let Ok(mut guard) = ICON_FILE_CACHE.lock() {
        if let Some((paths, cache)) = guard.as_mut() {
            if paths.as_slice() == roots {
                cache.insert(
                    key,
                    found.as_ref().map(|path| path.to_string_lossy().into_owned()),
                );
            }
        }
    }
    found
}

fn find_icon_file(dir: &std::path::Path, name: &str, depth: u32) -> Option<std::path::PathBuf> {
    find_icon_file_walk(dir, name, depth)
}

fn find_icon_file_walk(dir: &std::path::Path, name: &str, depth: u32) -> Option<std::path::PathBuf> {
    if depth > 5 {
        return None;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return None;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(found) = find_icon_file_walk(&path, name, depth + 1) {
                return Some(found);
            }
        } else if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
            if matches!(ext, "png" | "svg" | "xpm" | "jpg" | "jpeg" | "webp") {
                if path.file_stem().and_then(|s| s.to_str()) == Some(name) {
                    return Some(path);
                }
            }
        }
    }
    None
}

fn run_widget_flush(engine: &mut Engine, reg: &WidgetReg) {
    let ids = engine.object_ids();
    let mut wrapper_ids = Vec::new();
    let mut clip_ids = Vec::new();
    let mut icon_images = Vec::new();
    let mut icon_labels = Vec::new();
    for id in &ids {
        if engine.object(*id).is_some_and(|o| o.destroyed) {
            continue;
        }
        match engine.type_name(*id) {
            Some(name) if is_wrapper_type(name) => wrapper_ids.push(*id),
            Some("ClippingRectangle")
            | Some("ClippingWrapperRectangleInternal")
            | Some("ClippingWrapperRectangle") => clip_ids.push(*id),
            Some("IconImage") => icon_images.push(*id),
            Some("IconLabel") => icon_labels.push(*id),
            _ => {}
        }
    }
    for id in wrapper_ids {
        discover_wrapper_child(engine, id, reg);
        let type_name = engine.type_name(id).unwrap_or("WrapperItem").to_string();
        update_wrapper(engine, id, reg, &type_name);
    }
    for id in clip_ids {
        update_clipping(engine, id, reg);
    }
    for id in icon_images {
        let implicit = get_f64(engine, id, "implicitSize").unwrap_or(0.0);
        let auto_w = get_bool(engine, id, "__kani_auto_w").unwrap_or(false);
        let auto_h = get_bool(engine, id, "__kani_auto_h").unwrap_or(false);
        let mut w = get_f64(engine, id, "width").unwrap_or(0.0);
        let mut h = get_f64(engine, id, "height").unwrap_or(0.0);
        if implicit > 0.0 {
            if w <= 0.0 || auto_w {
                w = implicit;
                let _ = set_if_changed(engine, id, "width", QmlValue::Number(w));
                let _ = engine.set_property(id, "__kani_auto_w", QmlValue::Bool(true));
            }
            if h <= 0.0 || auto_h {
                h = implicit;
                let _ = set_if_changed(engine, id, "height", QmlValue::Number(h));
                let _ = engine.set_property(id, "__kani_auto_h", QmlValue::Bool(true));
            }
        }
        let actual = w.min(h);
        let _ = set_if_changed(engine, id, "actualSize", QmlValue::Number(actual));
        let _ = set_if_changed(engine, id, "backer", QmlValue::Object(id));
    }
    for id in icon_labels {
        let iw = get_f64(engine, id, "implicitWidth").unwrap_or(0.0);
        let ih = get_f64(engine, id, "implicitHeight").unwrap_or(0.0);
        if get_f64(engine, id, "width").unwrap_or(0.0) <= 0.0 && iw > 0.0 {
            let _ = set_if_changed(engine, id, "width", QmlValue::Number(iw));
        }
        if get_f64(engine, id, "height").unwrap_or(0.0) <= 0.0 && ih > 0.0 {
            let _ = set_if_changed(engine, id, "height", QmlValue::Number(ih));
        }
    }
}

fn is_wrapper_type(name: &str) -> bool {
    matches!(
        name,
        "WrapperItem"
            | "WrapperRectangle"
            | "WrapperMouseArea"
            | "ClippingWrapperRectangle"
            | "ClippingWrapperRectangleInternal"
            | "MarginWrapperManager"
            | "WrapperManager"
    )
}

fn discover_wrapper_child(engine: &mut Engine, wrapper: ObjectId, reg: &WidgetReg) {
    let existing = reg
        .borrow()
        .wrappers
        .get(&wrapper)
        .and_then(|st| st.child)
        .filter(|id| engine.object(*id).is_some());
    if existing.is_some() {
        register_child_listeners(engine, wrapper, existing, reg);
        return;
    }
    // Respect explicitly assigned child property.
    if let Ok(child_val) = engine.get_property(wrapper, "child") {
        if let Some(child) = child_val.as_object().filter(|id| engine.object(*id).is_some()) {
            if let Some(st) = reg.borrow_mut().wrappers.get_mut(&wrapper) {
                st.child = Some(child);
                st.discovered = true;
                st.child_listeners.clear();
            }
            register_child_listeners(engine, wrapper, Some(child), reg);
            let _ = set_if_changed(engine, wrapper, "initializedChild", QmlValue::Object(child));
            return;
        }
    }
    let child = engine
        .children(wrapper)
        .iter()
        .copied()
        .find(|child| {
            if engine.object(*child).is_none() {
                return false;
            }
            let type_name = engine.type_name(*child).unwrap_or("");
            if matches!(
                type_name,
                "Retainable" | "QsWindowAttached" | "border" | "Window"
            ) {
                return false;
            }
            if engine
                .object(*child)
                .and_then(|o| o.property("objectName"))
                .map(|p| p.value.to_js_string() == "__clipping_content")
                .unwrap_or(false)
            {
                return false;
            }
            engine
                .object(*child)
                .is_some_and(|o| o.property("width").is_some() && o.property("height").is_some())
        });
    if let Some(child) = child {
        if let Some(st) = reg.borrow_mut().wrappers.get_mut(&wrapper) {
            st.child = Some(child);
            st.discovered = true;
            st.child_listeners.clear();
        }
        let _ = set_if_changed(engine, wrapper, "child", QmlValue::Object(child));
        let _ = set_if_changed(engine, wrapper, "initializedChild", QmlValue::Object(child));
        register_child_listeners(engine, wrapper, Some(child), reg);
    }
}

fn register_child_listeners(engine: &mut Engine, wrapper: ObjectId, child: Option<ObjectId>, reg: &WidgetReg) {
    let Some(child) = child.filter(|id| engine.object(*id).is_some()) else {
        return;
    };
    for prop in ["implicitWidth", "implicitHeight", "width", "height"] {
        let need = {
            let mut state = reg.borrow_mut();
            let Some(st) = state.wrappers.get_mut(&wrapper) else {
                return;
            };
            if st.child_listeners.contains(prop) {
                false
            } else {
                st.child_listeners.insert(prop.to_string());
                true
            }
        };
        if need {
            let reg_c = reg.clone();
            let prop_static = prop.to_string();
            engine.register_native_property_listener(child, prop, move |engine, _object, _n, _v| {
                let _ = prop_static;
                let _ = &reg_c;
                let _ = engine;
                let _ = wrapper;
            });
        }
    }
}

fn update_wrapper(engine: &mut Engine, wrapper: ObjectId, reg: &WidgetReg, type_name: &str) {
    if engine.object(wrapper).is_none() {
        return;
    }
    if type_name == "WrapperManager" {
        // Plain base manager just tracks child/wrapper references.
        return;
    }
    {
        let mut state = reg.borrow_mut();
        let Some(st) = state.wrappers.get_mut(&wrapper) else {
            return;
        };
        if st.updating {
            return;
        }
        st.updating = true;
    }
    let st = {
        let state = reg.borrow();
        let Some(st) = state.wrappers.get(&wrapper) else {
            return;
        };
        (
            st.explicit_sides,
            st.override_implicit_w,
            st.override_implicit_h,
            st.last_implicit_w,
            st.last_implicit_h,
            st.child,
        )
    };
    let (explicit, override_w, override_h, last_implicit_w, last_implicit_h, child_opt) = st;
    let margin = get_f64(engine, wrapper, "margin").unwrap_or(0.0);
    let side = |name: &str, idx: usize| -> f64 {
        if explicit[idx] {
            get_f64(engine, wrapper, name).unwrap_or(0.0)
        } else {
            margin
        }
    };
    let base_top = side("topMargin", 0);
    let base_bottom = side("bottomMargin", 1);
    let base_left = side("leftMargin", 2);
    let base_right = side("rightMargin", 3);
    let extra = get_f64(engine, wrapper, "extraMargin").unwrap_or(0.0)
        + border_extra(engine, wrapper, type_name, reg);
    let left = base_left + extra;
    let right = base_right + extra;
    let top = base_top + extra;
    let bottom = base_bottom + extra;
    let resize_child = get_bool(engine, wrapper, "resizeChild").unwrap_or(true);

    // Keep non-explicit side properties equal to margin for QML reads.
    if !explicit[0] { let _ = set_if_changed(engine, wrapper, "topMargin", QmlValue::Number(margin)); }
    if !explicit[1] { let _ = set_if_changed(engine, wrapper, "bottomMargin", QmlValue::Number(margin)); }
    if !explicit[2] { let _ = set_if_changed(engine, wrapper, "leftMargin", QmlValue::Number(margin)); }
    if !explicit[3] { let _ = set_if_changed(engine, wrapper, "rightMargin", QmlValue::Number(margin)); }

    let child = child_opt.filter(|id| engine.object(*id).is_some());
    let (child_imp_w, child_imp_h, child_cur_w, child_cur_h) = match child {
        Some(child) => {
            let iw = get_f64(engine, child, "implicitWidth").unwrap_or(0.0);
            let ih = get_f64(engine, child, "implicitHeight").unwrap_or(0.0);
            let cw = get_f64(engine, child, "width").unwrap_or(0.0);
            let ch = get_f64(engine, child, "height").unwrap_or(0.0);
            (
                if iw > 0.0 { iw } else { cw },
                if ih > 0.0 { ih } else { ch },
                cw,
                ch,
            )
        }
        None => (0.0, 0.0, 0.0, 0.0),
    };
    let computed_implicit_w = override_w.unwrap_or(child_imp_w + left + right);
    let computed_implicit_h = override_h.unwrap_or(child_imp_h + top + bottom);
    let _ = set_if_changed(engine, wrapper, "implicitWidth", QmlValue::Number(computed_implicit_w));
    let _ = set_if_changed(engine, wrapper, "implicitHeight", QmlValue::Number(computed_implicit_h));

    let mut wrapper_w = get_f64(engine, wrapper, "width").unwrap_or(0.0);
    let mut wrapper_h = get_f64(engine, wrapper, "height").unwrap_or(0.0);
    let auto_w = wrapper_w <= 0.0 || (wrapper_w - last_implicit_w).abs() < 1e-9;
    let auto_h = wrapper_h <= 0.0 || (wrapper_h - last_implicit_h).abs() < 1e-9;
    if auto_w && computed_implicit_w > 0.0 {
        wrapper_w = computed_implicit_w;
        let _ = set_if_changed(engine, wrapper, "width", QmlValue::Number(wrapper_w));
    }
    if auto_h && computed_implicit_h > 0.0 {
        wrapper_h = computed_implicit_h;
        let _ = set_if_changed(engine, wrapper, "height", QmlValue::Number(wrapper_h));
    }

    if let Some(child) = child {
        let _ = set_if_changed(engine, child, "x", QmlValue::Number(left));
        let _ = set_if_changed(engine, child, "y", QmlValue::Number(top));
        let avail_w = (wrapper_w - left - right).max(0.0);
        let avail_h = (wrapper_h - top - bottom).max(0.0);
        let target_w = if resize_child && available_wrapper(wrapper_w, computed_implicit_w) {
            child_imp_w.max(avail_w)
        } else if child_cur_w <= 0.0 {
            child_imp_w
        } else {
            child_cur_w
        };
        let target_h = if resize_child && available_wrapper(wrapper_h, computed_implicit_h) {
            child_imp_h.max(avail_h)
        } else if child_cur_h <= 0.0 {
            child_imp_h
        } else {
            child_cur_h
        };
        if !(child_imp_w == 0.0 && !resize_child) {
            let _ = set_if_changed(engine, child, "width", QmlValue::Number(target_w));
        }
        if !(child_imp_h == 0.0 && !resize_child) {
            let _ = set_if_changed(engine, child, "height", QmlValue::Number(target_h));
        }
    }
    if let Some(st) = reg.borrow_mut().wrappers.get_mut(&wrapper) {
        st.last_implicit_w = computed_implicit_w;
        st.last_implicit_h = computed_implicit_h;
        st.updating = false;
    }
}

fn available_wrapper(wrapper_size: f64, implicit: f64) -> bool {
    wrapper_size > 0.0 && wrapper_size >= implicit - 0.01
}

fn border_extra(engine: &Engine, wrapper: ObjectId, type_name: &str, reg: &WidgetReg) -> f64 {
    match type_name {
        "WrapperRectangle" | "ClippingWrapperRectangle" | "ClippingWrapperRectangleInternal" => {
            if !get_bool(engine, wrapper, "contentInsideBorder").unwrap_or(true) {
                return 0.0;
            }
            read_border_width(engine, wrapper, reg)
        }
        _ => 0.0,
    }
}

fn read_border_width(engine: &Engine, object: ObjectId, _reg: &WidgetReg) -> f64 {
    match engine.get_property(object, "border").ok() {
        Some(QmlValue::Object(id)) => get_f64(engine, id, "width").unwrap_or(0.0),
        Some(QmlValue::Map(map)) => map.get("width").and_then(QmlValue::as_f64).unwrap_or(0.0),
        _ => 0.0,
    }
}

fn update_clipping(engine: &mut Engine, object: ObjectId, reg: &WidgetReg) {
    if engine.object(object).is_none() {
        return;
    }
    {
        let mut state = reg.borrow_mut();
        let Some(st) = state.clipping.get_mut(&object) else {
            return;
        };
        if st.updating {
            return;
        }
        st.updating = true;
    }
    let (content_item, border) = {
        let state = reg.borrow();
        state
            .clipping
            .get(&object)
            .map(|st| (st.content_item, st.border))
            .unwrap_or((None, None))
    };
    let inside = get_bool(engine, object, "contentInsideBorder").unwrap_or(true);
    let border_width = read_border_width(engine, object, reg).max(match border {
        Some(border) if engine.object(border).is_some() => get_f64(engine, border, "width").unwrap_or(0.0),
        _ => 0.0,
    });
    let radius = get_f64(engine, object, "radius").unwrap_or(0.0);
    let explicit = {
        let state = reg.borrow();
        state
            .clipping
            .get(&object)
            .map(|st| st.explicit_corners)
            .unwrap_or([false; 4])
    };
    for (idx, prop) in [
        "topLeftRadius", "topRightRadius", "bottomLeftRadius", "bottomRightRadius",
    ]
    .into_iter()
    .enumerate()
    {
        if !explicit[idx] {
            let _ = set_if_changed(engine, object, prop, QmlValue::Number(radius));
        }
    }
    let antialiasing = get_bool(engine, object, "antialiasing").unwrap_or(false)
        || radius > 0.0
        || [
            "topLeftRadius", "topRightRadius", "bottomLeftRadius", "bottomRightRadius",
        ]
        .iter()
        .any(|p| get_f64(engine, object, p).unwrap_or(0.0) > 0.0);
    let _ = set_if_changed(engine, object, "antialiasing", QmlValue::Bool(antialiasing));
    if let Some(content) = content_item.filter(|id| engine.object(*id).is_some()) {
        let margin = if inside { border_width } else { 0.0 };
        let w = get_f64(engine, object, "width").unwrap_or(0.0);
        let h = get_f64(engine, object, "height").unwrap_or(0.0);
        let _ = set_if_changed(engine, content, "x", QmlValue::Number(margin));
        let _ = set_if_changed(engine, content, "y", QmlValue::Number(margin));
        let _ = set_if_changed(engine, content, "width", QmlValue::Number((w - margin * 2.0).max(0.0)));
        let _ = set_if_changed(engine, content, "height", QmlValue::Number((h - margin * 2.0).max(0.0)));
    }
    if let Some(st) = reg.borrow_mut().clipping.get_mut(&object) {
        st.updating = false;
    }
}

fn get_f64(engine: &Engine, object: ObjectId, name: &str) -> Option<f64> {
    engine.get_property(object, name).ok().and_then(|v| v.as_f64())
}

fn get_bool(engine: &Engine, object: ObjectId, name: &str) -> Option<bool> {
    engine
        .get_property(object, name)
        .ok()
        .map(|v| v.is_truthy())
}

fn set_if_changed(engine: &mut Engine, object: ObjectId, name: &str, value: QmlValue) -> bool {
    if engine.object(object).is_none() {
        return false;
    }
    if let Ok(existing) = engine.get_property(object, name) {
        match (&existing, &value) {
            (QmlValue::Number(a), QmlValue::Number(b)) if (a - b).abs() < 1e-9 => return false,
            _ if existing == value => return false,
            _ => {}
        }
    }
    engine.set_property(object, name, value).map(|_| true).unwrap_or(false)
}

fn point_map(x: f64, y: f64) -> std::collections::BTreeMap<String, QmlValue> {
    let mut map = std::collections::BTreeMap::new();
    map.insert("x".into(), QmlValue::Number(x));
    map.insert("y".into(), QmlValue::Number(y));
    map
}

fn ensure_signal(meta: &mut qml_runtime::TypeMetadata, name: &str) {
    if !meta.signals.iter().any(|s| s.name == name) {
        meta.signals.push(qml_runtime::SignalMeta {
            name: name.to_string(),
            params: Vec::new(),
        });
    }
}

fn ensure_method(meta: &mut qml_runtime::TypeMetadata, name: &str) {
    if !meta.methods.iter().any(|m| m.name == name) {
        meta.methods.push(qml_runtime::MethodMeta {
            name: name.to_string(),
            params: Vec::new(),
            description: String::new(),
        });
    }
}
