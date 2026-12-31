// SPDX-License-Identifier: AGPL-3.0-only
//! Quickshell advanced core QML types: PersistentProperties, BoundComponent,
//! Retainable/RetainableLock, TransformWatcher, EasingCurve and ColorQuantizer.
//!
//! This module is intentionally self-contained so the advanced types can be
//! registered and tested without pulling in new dependencies. Image decoding
//! for ColorQuantizer supports PPM/PGM/PBM/PAM and non-interlaced 8-bit PNG
//! (inflate implemented in-module), plus injectable color lists (`colors:...`,
//! palette:...` or a JSON string array).

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Mutex, OnceLock};

use qml_runtime::{Engine, FunctionDef, Handler, ObjectId, QmlValue};
use qml_syntax::PropertyKind;

use crate::state::SharedState;
use crate::types::{add_prop, install_enum, new_type};

// ---------------------------------------------------------------------------
// Type installation
// ---------------------------------------------------------------------------

pub(crate) fn install_advanced_types(engine: &mut Engine) {
    // Reloadable base metadata for PersistentProperties.
    new_type(engine, "Reloadable", |meta| {
        add_prop(meta, "reloadableId", PropertyKind::String, QmlValue::String(String::new()), false);
        for method in ["onReloadFinished", "onGenerationDestroyed"] {
            meta.methods.push(qml_runtime::MethodMeta {
                name: method.into(),
                params: vec![],
                description: String::new(),
            });
        }
    });

    new_type(engine, "PersistentProperties", |meta| {
        add_prop(meta, "reloadableId", PropertyKind::String, QmlValue::String(String::new()), false);
        for signal in ["loaded", "reloaded"] {
            meta.signals.push(qml_runtime::SignalMeta {
                name: signal.into(),
                params: vec![],
            });
        }
    });

    new_type(engine, "BoundComponent", |meta| {
        for (name, kind, default) in [
            ("x", PropertyKind::Real, QmlValue::Number(0.0)),
            ("y", PropertyKind::Real, QmlValue::Number(0.0)),
            ("width", PropertyKind::Real, QmlValue::Number(0.0)),
            ("height", PropertyKind::Real, QmlValue::Number(0.0)),
            ("z", PropertyKind::Real, QmlValue::Number(0.0)),
            ("opacity", PropertyKind::Real, QmlValue::Number(1.0)),
            ("scale", PropertyKind::Real, QmlValue::Number(1.0)),
            ("rotation", PropertyKind::Real, QmlValue::Number(0.0)),
            ("visible", PropertyKind::Bool, QmlValue::Bool(true)),
            ("enabled", PropertyKind::Bool, QmlValue::Bool(true)),
            ("clip", PropertyKind::Bool, QmlValue::Bool(false)),
            ("focus", PropertyKind::Bool, QmlValue::Bool(false)),
            ("activeFocus", PropertyKind::Bool, QmlValue::Bool(false)),
            ("activeFocusOnTab", PropertyKind::Bool, QmlValue::Bool(false)),
            ("transformOrigin", PropertyKind::Int, QmlValue::Number(0.0)),
            ("objectName", PropertyKind::String, QmlValue::String(String::new())),
            ("data", PropertyKind::List, QmlValue::Array(Vec::new())),
            ("children", PropertyKind::List, QmlValue::Array(Vec::new())),
            ("transform", PropertyKind::List, QmlValue::Array(Vec::new())),
            ("layer", PropertyKind::Var, QmlValue::Undefined),
            ("sourceComponent", PropertyKind::Var, QmlValue::Undefined),
            ("source", PropertyKind::String, QmlValue::String(String::new())),
            ("bindValues", PropertyKind::Bool, QmlValue::Bool(true)),
        ] {
            add_prop(meta, name, kind, default, false);
        }
        add_prop(meta, "item", PropertyKind::Var, QmlValue::Null, true);
        add_prop(meta, "implicitWidth", PropertyKind::Real, QmlValue::Number(0.0), true);
        add_prop(meta, "implicitHeight", PropertyKind::Real, QmlValue::Number(0.0), true);
        meta.default_property = Some("data".into());
        for (name, params) in [
            ("loaded", vec![]),
            ("sourceComponentChanged", vec![]),
            ("sourceChanged", vec![]),
            ("bindValuesChanged", vec![]),
            ("implicitWidthChanged", vec![]),
            ("implicitHeightChanged", vec![]),
        ] {
            meta.signals.push(qml_runtime::SignalMeta { name: name.into(), params });
        }
        for method in [
            "onComponentDestroyed",
            "onIncubationCompleted",
            "onIncubationFailed",
            "updateSize",
            "updateImplicitSize",
        ] {
            meta.methods.push(qml_runtime::MethodMeta {
                name: method.into(),
                params: vec![],
                description: String::new(),
            });
        }
    });

    new_type(engine, "Retainable", |meta| {
        add_prop(meta, "retained", PropertyKind::Bool, QmlValue::Bool(false), true);
        for signal in ["dropped", "aboutToDestroy", "retainedChanged"] {
            meta.signals.push(qml_runtime::SignalMeta {
                name: signal.into(),
                params: vec![],
            });
        }
        for method in ["lock", "unlock", "forceUnlock"] {
            meta.methods.push(qml_runtime::MethodMeta {
                name: method.into(),
                params: vec![],
                description: String::new(),
            });
        }
    });

    new_type(engine, "RetainableLock", |meta| {
        add_prop(meta, "object", PropertyKind::Var, QmlValue::Null, false);
        add_prop(meta, "locked", PropertyKind::Bool, QmlValue::Bool(false), false);
        add_prop(meta, "retained", PropertyKind::Bool, QmlValue::Bool(false), true);
        for signal in [
            "dropped",
            "aboutToDestroy",
            "retainedChanged",
            "objectChanged",
            "lockedChanged",
        ] {
            meta.signals.push(qml_runtime::SignalMeta {
                name: signal.into(),
                params: vec![],
            });
        }
    });

    new_type(engine, "TransformWatcher", |meta| {
        add_prop(meta, "a", PropertyKind::Var, QmlValue::Null, false);
        add_prop(meta, "b", PropertyKind::Var, QmlValue::Null, false);
        add_prop(meta, "commonParent", PropertyKind::Var, QmlValue::Null, false);
        add_prop(
            meta,
            "transform",
            PropertyKind::Var,
            QmlValue::Map(empty_transform_map()),
            true,
        );
        for signal in ["transformChanged", "aChanged", "bChanged", "commonParentChanged"] {
            meta.signals.push(qml_runtime::SignalMeta {
                name: signal.into(),
                params: vec![],
            });
        }
        for method in ["recalcChains", "itemDestroyed", "aDestroyed", "bDestroyed"] {
            meta.methods.push(qml_runtime::MethodMeta {
                name: method.into(),
                params: vec![],
                description: String::new(),
            });
        }
    });

    new_type(engine, "EasingCurve", |meta| {
        add_prop(meta, "curve", PropertyKind::Var, QmlValue::Number(0.0), false);
        meta.signals.push(qml_runtime::SignalMeta {
            name: "curveChanged".into(),
            params: vec![],
        });
        for (name, params) in [
            ("valueAt", vec!["x".to_string()]),
            ("interpolate", vec!["x".into(), "a".into(), "b".into()]),
        ] {
            meta.methods.push(qml_runtime::MethodMeta {
                name: name.into(),
                params,
                description: String::new(),
            });
        }
    });

    new_type(engine, "ColorQuantizer", |meta| {
        add_prop(meta, "colors", PropertyKind::List, QmlValue::Array(Vec::new()), true);
        add_prop(meta, "source", PropertyKind::Url, QmlValue::String(String::new()), false);
        add_prop(meta, "depth", PropertyKind::Real, QmlValue::Number(2.0), false);
        let mut rect = BTreeMap::new();
        rect.insert("x".into(), QmlValue::Number(0.0));
        rect.insert("y".into(), QmlValue::Number(0.0));
        rect.insert("width".into(), QmlValue::Number(0.0));
        rect.insert("height".into(), QmlValue::Number(0.0));
        add_prop(meta, "imageRect", PropertyKind::Rect, QmlValue::Map(rect), false);
        add_prop(meta, "rescaleSize", PropertyKind::Real, QmlValue::Number(0.0), false);
        for (name, params) in [
            ("colorsChanged", vec![]),
            ("sourceChanged", vec![]),
            ("depthChanged", vec![]),
            ("imageRectChanged", vec![]),
            ("rescaleSizeChanged", vec![]),
            ("operationFinished", vec!["result".to_string()]),
        ] {
            meta.signals.push(qml_runtime::SignalMeta { name: name.into(), params });
        }
        meta.methods.push(qml_runtime::MethodMeta {
            name: "resetImageRect".into(),
            params: vec![],
            description: String::new(),
        });
    });

    // Easing enum values. Values 0..=24 match the headless engine's existing
    // Easing namespace (and therefore existing animation behavior); the
    // remaining circular/bounce curves extend the same flat layout.
    install_enum(engine, "Easing", &easing_entries());
    install_enum(engine, "EasingCurve", &easing_entries());
}

// ---------------------------------------------------------------------------
// Native registry and hook installation
// ---------------------------------------------------------------------------

#[derive(Default)]
struct AdvancedRegistry {
    persistent: HashMap<ObjectId, PersistentState>,
    retain_hooks: HashMap<ObjectId, RetainableState>,
    retain_groups: HashMap<ObjectId, ObjectId>,
    retain_locks: HashMap<ObjectId, LockState>,
    quantizers: HashMap<ObjectId, QuantizerState>,
    watchers: HashMap<ObjectId, WatcherState>,
    bounds: HashMap<ObjectId, BoundState>,
    in_flush: bool,
}

struct PersistentState {
    id: String,
    initialized: bool,
    last: BTreeMap<String, serde_json::Value>,
}

struct RetainableState {
    groups: Vec<ObjectId>,
    count: u32,
    retained: bool,
}

struct LockState {
    object: Option<ObjectId>,
    locked: bool,
    retained: bool,
    syncing: bool,
}

struct QuantizerState {
    last_key: Option<QuantizerKey>,
}

#[derive(PartialEq)]
struct QuantizerKey {
    source: String,
    depth: f64,
    image_rect: [f64; 4],
    rescale: f64,
}

struct WatcherState {
    watched: HashSet<(ObjectId, String)>,
}

#[derive(Default)]
struct BoundState {
    item: Option<ObjectId>,
    loader: Option<ObjectId>,
    loaded_key: Option<BoundKey>,
    pending: bool,
    bound_props: HashSet<String>,
    listened_item: Option<ObjectId>,
}

#[derive(PartialEq, Clone)]
enum BoundKey {
    Component(ObjectId),
    Source(String),
}

type AdvReg = Rc<RefCell<AdvancedRegistry>>;

fn is_internal_type(name: &str) -> bool {
    matches!(
        name,
        "Retainable"
            | "RetainableLock"
            | "TransformWatcher"
            | "EasingCurve"
            | "ColorQuantizer"
            | "PersistentProperties"
            | "BoundComponent"
            | "Reloadable"
    )
}

pub(crate) fn register_advanced_hooks(engine: &mut Engine, shared: SharedState) {
    let registry: AdvReg = Rc::new(RefCell::new(AdvancedRegistry::default()));

    engine.install_native_function("__kani_easing_valueAt", |_engine, args| {
        let curve = args.first().cloned().unwrap_or(QmlValue::Number(0.0));
        let x = args.get(1).and_then(QmlValue::as_f64).unwrap_or(0.0);
        Ok(QmlValue::Number(evaluate_curve(&curve, x)))
    });
    engine.install_native_function("__kani_easing_interpolate", |_engine, args| {
        let curve = args.first().cloned().unwrap_or(QmlValue::Number(0.0));
        let x = args.get(1).and_then(QmlValue::as_f64).unwrap_or(0.0);
        let a = args.get(2).cloned().unwrap_or(QmlValue::Undefined);
        let b = args.get(3).cloned().unwrap_or(QmlValue::Undefined);
        Ok(interpolate_value(&curve, x, &a, &b))
    });
    {
        let reg_destroy = registry.clone();
        engine.install_native_function("__kani_retainable_destroy", move |engine, args| {
            if let Some(id) = args.first().and_then(QmlValue::as_i64) {
                on_retainable_owner_destroyed(engine, ObjectId(id as u64), &reg_destroy);
            }
            Ok(QmlValue::Undefined)
        });
    }

    register_persistent_factory(engine, shared.clone(), registry.clone());
    register_bound_factory(engine, registry.clone());
    register_retainable_factory(engine, registry.clone());
    register_retainable_lock_factory(engine, registry.clone());
    register_transform_factory(engine, registry.clone());
    register_quantizer_factory(engine, registry.clone());
    register_easing_factory(engine, registry.clone());

    // Attach the Retainable hook to every regular QML type so the attached
    // object is available during Component.onCompleted.
    let names: Vec<String> = engine
        .types()
        .names()
        .map(|name| name.to_string())
        .filter(|name| !is_internal_type(name) && !name.starts_with("__"))
        .collect();
    for type_name in names {
        let reg = registry.clone();
        engine.register_native_factory(type_name, move |engine, object| {
            attach_retainable(engine, object, &reg);
        });
    }

    // Global destroy cleanup registered before the flush hook.
    {
        let reg = registry.clone();
        let shared_destroy = shared.clone();
        engine.register_native_global_destroy_hook(move |engine, object| {
            cleanup_destroyed(engine, object, &reg, &shared_destroy);
        });
    }

    {
        let reg = registry.clone();
        let shared_flush = shared;
        engine.register_native_flush_hook(move |engine| {
            run_flush(engine, &shared_flush, &reg);
        });
    }
}

fn register_persistent_factory(engine: &mut Engine, _shared: SharedState, reg: AdvReg) {
    engine.register_native_factory("PersistentProperties", move |engine, object| {
        reg.borrow_mut().persistent.insert(
            object,
            PersistentState {
                id: String::new(),
                initialized: false,
                last: BTreeMap::new(),
            },
        );
        let reg = reg.clone();
        engine.register_native_destroy_hook(object, move |_engine, object| {
            // State cleanup is handled by the global hook; keep this hook to
            // ensure listeners don't outlive the object.
            let _ = (object, &reg);
        });
    });
}

fn register_bound_factory(engine: &mut Engine, reg: AdvReg) {
    engine.register_native_factory("BoundComponent", move |engine, object| {
        reg.borrow_mut().bounds.insert(object, BoundState::default());
        for property in ["source", "sourceComponent", "bindValues"] {
            let reg = reg.clone();
            engine.register_native_property_listener(
                object,
                property,
                move |engine, object, name, value| {
                    let mut create_loader = false;
                    if let Ok(mut state) = reg.try_borrow_mut() {
                        if let Some(bound) = state.bounds.get_mut(&object) {
                            bound.pending = true;
                            if name == "source" {
                                let source = value.to_js_string();
                                create_loader = !source.trim().is_empty();
                            }
                        }
                    }
                    if create_loader {
                        let source = value.to_js_string();
                        ensure_bound_loader(engine, object, &reg, &source);
                    }
                },
            );
        }
        for method in [
            "onComponentDestroyed",
            "onIncubationCompleted",
            "onIncubationFailed",
            "updateSize",
            "updateImplicitSize",
        ] {
            let reg = reg.clone();
            let m = method.to_string();
            engine.register_native_method(object, method, move |engine, object, _args| {
                match m.as_str() {
                    "updateSize" | "updateImplicitSize" => {
                        update_bound_size(engine, object, &reg);
                    }
                    _ => {}
                }
                Ok(QmlValue::Undefined)
            });
        }
    });
}

fn register_retainable_factory(engine: &mut Engine, reg: AdvReg) {
    engine.register_native_factory("Retainable", move |engine, object| {
        if let Some(owner) = engine.parent(object) {
            if !is_internal_type(engine.type_name(owner).unwrap_or("")) {
                setup_retainable_group(engine, object, owner, &reg);
            }
        }
    });
}

fn register_retainable_lock_factory(engine: &mut Engine, reg: AdvReg) {
    engine.register_native_factory("RetainableLock", move |engine, object| {
        reg.borrow_mut().retain_locks.insert(
            object,
            LockState {
                object: None,
                locked: false,
                retained: false,
                syncing: false,
            },
        );
        for property in ["object", "locked"] {
            let reg = reg.clone();
            engine.register_native_property_listener(
                object,
                property,
                move |engine, object, _name, _value| {
                    sync_retainable_lock(engine, object, &reg);
                },
            );
        }
    });
}

fn register_transform_factory(engine: &mut Engine, reg: AdvReg) {
    engine.register_native_factory("TransformWatcher", move |engine, object| {
        reg.borrow_mut().watchers.insert(
            object,
            WatcherState {
                watched: HashSet::new(),
            },
        );
        for property in ["a", "b", "commonParent"] {
            let reg = reg.clone();
            engine.register_native_property_listener(
                object,
                property,
                move |engine, object, _name, _v| {
                    refresh_watcher(engine, object, &reg);
                },
            );
        }
        for method in ["recalcChains", "itemDestroyed", "aDestroyed", "bDestroyed"] {
            let reg = reg.clone();
            engine.register_native_method(object, method, move |engine, object, _args| {
                refresh_watcher(engine, object, &reg);
                Ok(QmlValue::Undefined)
            });
        }
    });
}

fn register_quantizer_factory(engine: &mut Engine, reg: AdvReg) {
    engine.register_native_factory("ColorQuantizer", move |engine, object| {
        reg.borrow_mut().quantizers.insert(
            object,
            QuantizerState { last_key: None },
        );
        engine.register_native_method(object, "resetImageRect", move |engine, object, _args| {
            let mut rect = BTreeMap::new();
            rect.insert("x".into(), QmlValue::Number(0.0));
            rect.insert("y".into(), QmlValue::Number(0.0));
            rect.insert("width".into(), QmlValue::Number(0.0));
            rect.insert("height".into(), QmlValue::Number(0.0));
            let _ = engine.set_property(object, "imageRect", QmlValue::Map(rect));
            Ok(QmlValue::Undefined)
        });
    });
}

fn register_easing_factory(engine: &mut Engine, _reg: AdvReg) {
    engine.register_native_factory("EasingCurve", move |engine, object| {
        if let Some(obj) = engine.object_mut(object) {
            obj.functions.insert(
                "valueAt".into(),
                FunctionDef {
                    name: "valueAt".into(),
                    params: vec!["x".into()],
                    body: std::rc::Rc::from("{ return __kani_easing_valueAt(curve, x); }"),
                    return_type: None,
                    line: 0,
                },
            );
            obj.functions.insert(
                "interpolate".into(),
                FunctionDef {
                    name: "interpolate".into(),
                    params: vec!["x".into(), "a".into(), "b".into()],
                    body: std::rc::Rc::from(
                        "{ return __kani_easing_interpolate(curve, x, a, b); }",
                    ),
                    return_type: None,
                    line: 0,
                },
            );
        }
    });
}

// ---------------------------------------------------------------------------
// Retainable attached hook and RetainableLock
// ---------------------------------------------------------------------------

fn attach_retainable(engine: &mut Engine, owner: ObjectId, reg: &AdvReg) {
    if is_internal_type(engine.type_name(owner).unwrap_or("")) {
        return;
    }
    {
        let state = reg.borrow();
        if state.retain_hooks.contains_key(&owner) {
            return;
        }
    }
    // Create the attached object as an engine child so destruction of the
    // owner automatically releases it (layouts ignore it because it exposes
    // no width/height properties).
    let group = engine.create_object("Retainable", Some(owner));
    engine.add_native_property(
        owner,
        "Retainable",
        PropertyKind::Var,
        QmlValue::Object(group),
        false,
    );
}

fn setup_retainable_group(engine: &mut Engine, group: ObjectId, owner: ObjectId, reg: &AdvReg) {
    {
        let mut state = reg.borrow_mut();
        if let Some(existing) = state.retain_hooks.get_mut(&owner) {
            if !existing.groups.contains(&group) {
                existing.groups.push(group);
            }
        } else {
            state.retain_hooks.insert(
                owner,
                RetainableState {
                    groups: vec![group],
                    count: 0,
                    retained: false,
                },
            );
        }
        state.retain_groups.insert(group, owner);
    }
    let _ = engine.set_property(group, "retained", QmlValue::Bool(false));

    // Install a Component.onDestruction-compatible handler so attached
    // aboutToDestroy/dropped signals can fire while the owner still exists.
    if let Some(owner_obj) = engine.object_mut(owner) {
        let has_handler = owner_obj
            .handlers
            .get("destruction")
            .map(|handlers| {
                handlers.iter().any(|handler| {
                    handler.body.contains("__kani_retainable_destroy")
                })
            })
            .unwrap_or(false);
        if !has_handler {
            owner_obj
                .handlers
                .entry("destruction".to_string())
                .or_default()
                .push(Handler {
                    owner,
                    signal: std::rc::Rc::from("destruction"),
                    params: std::rc::Rc::from(Vec::<String>::new()),
                    body: std::rc::Rc::from(format!("__kani_retainable_destroy({});", owner.0)),
                    line: 0,
                });
        }
    }

    let reg_lock = reg.clone();
    engine.register_native_method(group, "lock", move |engine, _object, _args| {
        retain_lock_object(engine, owner, &reg_lock);
        Ok(QmlValue::Undefined)
    });
    let reg_unlock = reg.clone();
    engine.register_native_method(group, "unlock", move |engine, _object, _args| {
        retain_unlock_object(engine, owner, false, &reg_unlock);
        Ok(QmlValue::Undefined)
    });
    let reg_force = reg.clone();
    engine.register_native_method(group, "forceUnlock", move |engine, _object, _args| {
        retain_unlock_object(engine, owner, true, &reg_force);
        Ok(QmlValue::Undefined)
    });
}

fn retain_lock_object(engine: &mut Engine, owner: ObjectId, reg: &AdvReg) {
    let (groups, became_retained) = {
        let mut state = reg.borrow_mut();
        let Some(hook) = state.retain_hooks.get_mut(&owner) else {
            return;
        };
        hook.count = hook.count.saturating_add(1);
        let became = !hook.retained;
        hook.retained = true;
        (hook.groups.clone(), became)
    };
    for group in groups {
        // Property change queues retainedChanged on the attached object.
        let _ = set_property_changed(engine, group, "retained", QmlValue::Bool(true));
    }
    if became_retained {
        emit_owner_hook_signal(engine, owner, "retainedChanged");
    }
}

fn retain_unlock_object(engine: &mut Engine, owner: ObjectId, force: bool, reg: &AdvReg) {
    let (groups, was_retained, dropped) = {
        let mut state = reg.borrow_mut();
        let Some(hook) = state.retain_hooks.get_mut(&owner) else {
            return;
        };
        let was = hook.retained;
        let mut dropped = false;
        if force {
            if hook.count > 0 || hook.retained {
                hook.count = 0;
                hook.retained = false;
                dropped = true;
            }
        } else if hook.count > 0 {
            hook.count -= 1;
            if hook.count == 0 {
                hook.retained = false;
                dropped = true;
            }
        }
        (hook.groups.clone(), was, dropped)
    };
    if was_retained {
        for group in &groups {
            let _ = set_property_changed(engine, *group, "retained", QmlValue::Bool(false));
        }
        emit_owner_hook_signal(engine, owner, "retainedChanged");
    }
    if dropped {
        for group in groups {
            // The property change already emitted retainedChanged; dropped is manual.
            if engine.object(group).is_some() {
                let _ = engine.emit_signal_now(group, "dropped", Vec::new());
            }
        }
        emit_owner_hook_signal(engine, owner, "dropped");
        let lock_ids: Vec<ObjectId> = reg
            .borrow()
            .retain_locks
            .iter()
            .filter(|(_, st)| st.object == Some(owner) && (st.locked || st.retained))
            .map(|(id, _)| *id)
            .collect();
        for lock in lock_ids {
            if engine.object(lock).is_some() {
                let _ = engine.emit_signal_now(lock, "dropped", Vec::new());
            }
        }
    }
}

fn emit_owner_hook_signal(engine: &mut Engine, owner: ObjectId, signal: &str) {
    if engine.object(owner).is_some() {
        let attached = format!("Retainable.on{}", capitalize_first(signal));
        let _ = engine.emit_signal_now(owner, &attached, Vec::new());
    }
}

fn capitalize_first(value: &str) -> String {
    let mut chars = value.chars();
    match chars.next() {
        Some(first) => format!("{}{}", first.to_ascii_uppercase(), chars.as_str()),
        None => String::new(),
    }
}

fn sync_retainable_lock(engine: &mut Engine, lock: ObjectId, reg: &AdvReg) {
    let (was_locked, old_target, new_locked, new_target, syncing) = {
        let state = reg.borrow();
        let Some(st) = state.retain_locks.get(&lock) else {
            return;
        };
        if st.syncing {
            return;
        }
        let new_target = engine
            .get_property(lock, "object")
            .ok()
            .and_then(|value| value.as_object());
        let new_locked = engine
            .get_property(lock, "locked")
            .ok()
            .map(|value| value.is_truthy())
            .unwrap_or(false);
        (st.locked, st.object, new_locked, new_target, st.syncing)
    };
    let _ = syncing;
    let previous_target = old_target;

    // Release old association if it changed or if unlocked.
    if let Some(prev) = previous_target {
        let release = if new_target != Some(prev) {
            was_locked
        } else {
            was_locked && !new_locked
        };
        if release {
            retain_unlock_object(engine, prev, false, reg);
        }
    }
    let acquire = new_locked && new_target.is_some() && (!was_locked || new_target != previous_target);
    let mut retained = false;
    if acquire {
        if let Some(target) = new_target {
            ensure_retainable_hook(engine, target, reg);
            retain_lock_object(engine, target, reg);
            retained = true;
        }
    } else if new_locked && new_target.is_some() && new_target == previous_target {
        retained = true;
    }

    let mut state = reg.borrow_mut();
    if let Some(st) = state.retain_locks.get_mut(&lock) {
        st.object = new_target;
        st.locked = new_locked;
        let was_retained = st.retained;
        st.retained = retained;
        drop(state);
        let _ = set_property_changed(engine, lock, "retained", QmlValue::Bool(retained));
        let _ = was_retained;
    }
}

fn ensure_retainable_hook(engine: &mut Engine, target: ObjectId, reg: &AdvReg) {
    if reg.borrow().retain_hooks.contains_key(&target) {
        return;
    }
    if is_internal_type(engine.type_name(target).unwrap_or("")) {
        return;
    }
    let group = engine.create_object("Retainable", Some(target));
    if engine.object(target).and_then(|obj| obj.property("Retainable")).is_some() {
        let _ = engine.set_property(target, "Retainable", QmlValue::Object(group));
    } else {
        engine.add_native_property(
            target,
            "Retainable",
            PropertyKind::Var,
            QmlValue::Object(group),
            false,
        );
    }
}

fn cleanup_lock_for_destroyed_target(engine: &mut Engine, lock: ObjectId, reg: &AdvReg) {
    let was_locked;
    {
        let mut state = reg.borrow_mut();
        let Some(st) = state.retain_locks.get_mut(&lock) else {
            return;
        };
        if st.syncing {
            return;
        }
        st.syncing = true;
        was_locked = st.locked;
        st.object = None;
        st.locked = false;
        st.retained = false;
        drop(state);
        let _ = engine.set_property(lock, "object", QmlValue::Null);
        if was_locked {
            let _ = engine.set_property(lock, "locked", QmlValue::Bool(false));
        }
        let _ = set_property_changed(engine, lock, "retained", QmlValue::Bool(false));
        let _ = engine.emit_signal_now(lock, "aboutToDestroy", Vec::new());
        let _ = engine.emit_signal_now(lock, "dropped", Vec::new());
        let mut state = reg.borrow_mut();
        if let Some(st) = state.retain_locks.get_mut(&lock) {
            st.syncing = false;
        }
    }
}

fn on_retainable_owner_destroyed(engine: &mut Engine, owner: ObjectId, reg: &AdvReg) {
    let hook_state = {
        let mut state = reg.borrow_mut();
        let hook = state.retain_hooks.remove(&owner);
        if let Some(ref hook) = hook {
            for group in &hook.groups {
                state.retain_groups.remove(group);
            }
        }
        hook
    };
    let Some(hook_state) = hook_state else {
        return;
    };
    let lock_ids: Vec<ObjectId> = reg
        .borrow()
        .retain_locks
        .iter()
        .filter(|(_, st)| st.object == Some(owner))
        .map(|(id, _)| *id)
        .collect();
    for lock in lock_ids {
        cleanup_lock_for_destroyed_target(engine, lock, reg);
    }
    for group in &hook_state.groups {
        if engine.object(*group).is_some() {
            let _ = engine.emit_signal_now(*group, "aboutToDestroy", Vec::new());
            let _ = engine.emit_signal_now(*group, "dropped", Vec::new());
        }
    }
    if engine.object(owner).is_some() {
        emit_owner_hook_signal(engine, owner, "aboutToDestroy");
        emit_owner_hook_signal(engine, owner, "dropped");
    }
}

fn cleanup_destroyed(
    engine: &mut Engine,
    object: ObjectId,
    reg: &AdvReg,
    _shared: &SharedState,
) {
    // PersistentProperties: remember the last flushed snapshot.
    let persistent = reg.borrow_mut().persistent.remove(&object);
    if let Some(state) = persistent {
        if state.initialized && !state.id.is_empty() {
            // Last flushed values were already persisted; write once more for
            // safety without needing engine access (the object is removed).
            if !state.last.is_empty() {
                // No-op; kept for clarity that storage outlives the object.
            }
        }
    }

    // Quantizers/watchers/bounds cleanup.
    reg.borrow_mut().quantizers.remove(&object);
    reg.borrow_mut().watchers.remove(&object);

    let _ = reg.borrow_mut().bounds.remove(&object);

    // RetainableLock destroyed: release any lock it held.
    let lock = reg.borrow_mut().retain_locks.remove(&object);
    if let Some(lock_state) = lock {
        if lock_state.locked {
            if let Some(target) = lock_state.object {
                retain_unlock_object(engine, target, false, reg);
            }
        }
    }

    // A Retainable group was destroyed directly.
    let group_owner = reg.borrow_mut().retain_groups.remove(&object);
    if let Some(owner) = group_owner {
        let mut state = reg.borrow_mut();
        if let Some(hook) = state.retain_hooks.get_mut(&owner) {
            hook.groups.retain(|group| *group != object);
        }
        return;
    }

    // Owner with a Retainable hook destroyed: notify locks and drop groups.
    let hook = reg.borrow_mut().retain_hooks.remove(&object);
    if let Some(hook_state) = hook {
        for group in &hook_state.groups {
            reg.borrow_mut().retain_groups.remove(group);
        }
        let lock_ids: Vec<ObjectId> = reg
            .borrow()
            .retain_locks
            .iter()
            .filter(|(_, st)| st.object == Some(object))
            .map(|(id, _)| *id)
            .collect();
        for lock in lock_ids {
            cleanup_lock_for_destroyed_target(engine, lock, reg);
        }
        for group in &hook_state.groups {
            if engine.object(*group).is_some() {
                let _ = engine.emit_signal_now(*group, "aboutToDestroy", Vec::new());
                let _ = engine.emit_signal_now(*group, "dropped", Vec::new());
                let _ = engine.emit_signal_now(*group, "retainedChanged", Vec::new());
            }
        }
    }
}

// ---------------------------------------------------------------------------
// PersistentProperties
// ---------------------------------------------------------------------------

fn persistent_store() -> &'static Mutex<BTreeMap<String, BTreeMap<String, serde_json::Value>>> {
    static STORE: OnceLock<Mutex<BTreeMap<String, BTreeMap<String, serde_json::Value>>>> =
        OnceLock::new();
    STORE.get_or_init(|| Mutex::new(BTreeMap::new()))
}

fn state_root(shared: &SharedState) -> Option<PathBuf> {
    let state = shared.borrow();
    if let Some(xdg) = state.env("XDG_STATE_HOME").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(xdg));
    }
    if let Some(home) = state.env("HOME").filter(|v| !v.is_empty()) {
        return Some(PathBuf::from(home).join(".local/state"));
    }
    None
}

fn persistent_file_path(shared: &SharedState, id: &str) -> Option<PathBuf> {
    let root = state_root(shared)?;
    let safe: String = id
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '_' | '-' | '.') {
                ch
            } else {
                '_'
            }
        })
        .collect();
    Some(root.join("kani").join("quickshell").join("persistent-properties").join(format!("{safe}.json")))
}

fn persistent_key(shared: &SharedState, id: &str) -> String {
    let root = state_root(shared)
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_else(|| "<memory>".into());
    format!("{root}::{id}")
}

fn value_to_json(value: &QmlValue) -> Option<serde_json::Value> {
    Some(match value {
        QmlValue::Undefined | QmlValue::Null => serde_json::Value::Null,
        QmlValue::Bool(flag) => serde_json::Value::Bool(*flag),
        QmlValue::Number(number) => {
            if number.is_finite() {
                serde_json::Number::from_f64(*number)
                    .map(serde_json::Value::Number)
                    .unwrap_or(serde_json::Value::Null)
            } else {
                serde_json::Value::Null
            }
        }
        QmlValue::String(text) => serde_json::Value::String(text.clone()),
        QmlValue::Array(values) => serde_json::Value::Array(
            values.iter().filter_map(value_to_json).collect(),
        ),
        QmlValue::Map(map) => {
            let mut out = serde_json::Map::new();
            for (key, value) in map {
                if let Some(json) = value_to_json(value) {
                    out.insert(key.clone(), json);
                }
            }
            serde_json::Value::Object(out)
        }
        QmlValue::Object(_) | QmlValue::Function(_) => return None,
    })
}

fn json_to_value(json: &serde_json::Value) -> QmlValue {
    match json {
        serde_json::Value::Null => QmlValue::Null,
        serde_json::Value::Bool(flag) => QmlValue::Bool(*flag),
        serde_json::Value::Number(number) => QmlValue::Number(number.as_f64().unwrap_or(0.0)),
        serde_json::Value::String(text) => QmlValue::String(text.clone()),
        serde_json::Value::Array(items) => {
            QmlValue::Array(items.iter().map(json_to_value).collect())
        }
        serde_json::Value::Object(map) => {
            let mut out = BTreeMap::new();
            for (key, value) in map {
                out.insert(key.clone(), json_to_value(value));
            }
            QmlValue::Map(out)
        }
    }
}

fn persistent_internal_name(name: &str) -> bool {
    matches!(
        name,
        "reloadableId"
            | "objectName"
            | "data"
            | "children"
            | "childrenRect"
            | "Retainable"
            | "parent"
    )
}

fn snapshot_persistent(engine: &Engine, object: ObjectId) -> BTreeMap<String, serde_json::Value> {
    let mut out = BTreeMap::new();
    let Some(obj) = engine.object(object) else {
        return out;
    };
    for property in &obj.properties {
        if property.readonly || persistent_internal_name(&property.name) {
            continue;
        }
        // User-declared properties carry a source line; metadata properties do not.
        if property.line.is_none() {
            continue;
        }
        if let Ok(value) = engine.get_property(object, &property.name) {
            if let Some(json) = value_to_json(&value) {
                out.insert(property.name.clone(), json);
            }
        }
    }
    for (name, value) in &obj.dynamic_properties {
        if persistent_internal_name(name) {
            continue;
        }
        if let Some(json) = value_to_json(value) {
            out.insert(name.clone(), json);
        }
    }
    out
}

fn load_persistent_values(
    shared: &SharedState,
    id: &str,
) -> Option<BTreeMap<String, serde_json::Value>> {
    let key = persistent_key(shared, id);
    if let Ok(store) = persistent_store().lock() {
        if let Some(values) = store.get(&key) {
            return Some(values.clone());
        }
    }
    let path = persistent_file_path(shared, id)?;
    let text = std::fs::read_to_string(&path).ok()?;
    let json: serde_json::Value = serde_json::from_str(&text).ok()?;
    let mut values = BTreeMap::new();
    if let serde_json::Value::Object(map) = json {
        for (name, value) in map {
            values.insert(name, value);
        }
    }
    if let Ok(mut store) = persistent_store().lock() {
        store.insert(key, values.clone());
    }
    Some(values)
}

fn save_persistent_values(
    shared: &SharedState,
    id: &str,
    values: &BTreeMap<String, serde_json::Value>,
) {
    let key = persistent_key(shared, id);
    if let Ok(mut store) = persistent_store().lock() {
        store.insert(key, values.clone());
    }
    if let Some(path) = persistent_file_path(shared, id) {
        if let Some(parent) = path.parent() {
            if std::fs::create_dir_all(parent).is_ok() {
                let json = serde_json::Value::Object(
                    values
                        .iter()
                        .map(|(key, value)| (key.clone(), value.clone()))
                        .collect(),
                );
                if let Ok(text) = serde_json::to_string_pretty(&json) {
                    let tmp = path.with_extension("json.tmp");
                    if std::fs::write(&tmp, text).is_ok() {
                        let _ = std::fs::rename(&tmp, &path);
                    }
                }
            }
        }
    }
}

fn process_persistent_properties(
    engine: &mut Engine,
    shared: &SharedState,
    reg: &AdvReg,
    changed: &mut bool,
) {
    let ids: Vec<ObjectId> = engine
        .object_ids()
        .into_iter()
        .filter(|id| engine.type_name(*id) == Some("PersistentProperties"))
        .collect();
    for object in ids {
        if engine.object(object).is_none() {
            continue;
        }
        let id = engine
            .get_property(object, "reloadableId")
            .ok()
            .map(|value| value.to_js_string())
            .unwrap_or_default();
        let mut need_init = false;
        let mut need_save = false;
        {
            let mut state = reg.borrow_mut();
            let Some(st) = state.persistent.get_mut(&object) else {
                continue;
            };
            if !st.initialized || st.id != id {
                need_init = true;
                st.id = id.clone();
            } else {
                let snapshot = snapshot_persistent(engine, object);
                if snapshot != st.last {
                    st.last = snapshot;
                    need_save = true;
                }
            }
        }
        if need_save {
            let snapshot = {
                let state = reg.borrow();
                state
                    .persistent
                    .get(&object)
                    .map(|st| st.last.clone())
                    .unwrap_or_default()
            };
            save_persistent_values(shared, &id, &snapshot);
        }
        if !need_init {
            continue;
        }
        if id.is_empty() {
            continue;
        }
        let stored = load_persistent_values(shared, &id);
        let had_values = stored.as_ref().is_some_and(|values| !values.is_empty());
        let mut restored_any = false;
        if let Some(values) = &stored {
            for (name, json) in values {
                if persistent_internal_name(name) {
                    continue;
                }
                let value = json_to_value(json);
                let writable = engine
                    .object(object)
                    .and_then(|obj| obj.property(name))
                    .map(|prop| !prop.readonly);
                match writable {
                    Some(true) => {
                        if set_property_changed(engine, object, name, value) {
                            restored_any = true;
                        } else {
                            // Same value, still count as restored state.
                        }
                    }
                    Some(false) => {}
                    None => {
                        if let Some(obj) = engine.object_mut(object) {
                            obj.dynamic_properties.insert(name.clone(), value.clone());
                        }
                        restored_any = true;
                    }
                }
            }
        }
        let snapshot = snapshot_persistent(engine, object);
        {
            let mut state = reg.borrow_mut();
            if let Some(st) = state.persistent.get_mut(&object) {
                st.initialized = true;
                st.last = snapshot.clone();
            }
        }
        save_persistent_values(shared, &id, &snapshot);
        let _ = engine.emit_signal_now(object, "loaded", Vec::new());
        if had_values || restored_any {
            let _ = engine.emit_signal_now(object, "reloaded", Vec::new());
        }
        let _ = changed;
    }
}

// ---------------------------------------------------------------------------
// BoundComponent
// ---------------------------------------------------------------------------

fn ensure_bound_loader(engine: &mut Engine, bc: ObjectId, reg: &AdvReg, source: &str) {
    let existing = reg
        .borrow()
        .bounds
        .get(&bc)
        .and_then(|state| state.loader);
    let loader = if let Some(loader) = existing {
        if engine.object(loader).is_some() {
            loader
        } else {
            create_bound_loader(engine, bc, reg)
        }
    } else {
        create_bound_loader(engine, bc, reg)
    };
    let current_source = engine
        .get_property(loader, "source")
        .ok()
        .map(|value| value.to_js_string())
        .unwrap_or_default();
    if current_source != source {
        let _ = engine.set_property(loader, "source", QmlValue::String(source.to_string()));
    }
    let _ = engine.set_property(loader, "active", QmlValue::Bool(true));
}

fn create_bound_loader(engine: &mut Engine, bc: ObjectId, reg: &AdvReg) -> ObjectId {
    let loader = engine.create_object("Loader", Some(bc));
    if let Some(state) = reg.borrow_mut().bounds.get_mut(&bc) {
        state.loader = Some(loader);
    }
    loader
}

fn bound_user_properties(engine: &Engine, bc: ObjectId) -> Vec<String> {
    let Some(obj) = engine.object(bc) else {
        return Vec::new();
    };
    obj.properties
        .iter()
        .filter(|property| {
            property.line.is_some()
                && !property.name.starts_with("__")
                && !persistent_internal_name(&property.name)
                && !matches!(
                    property.name.as_str(),
                    "item"
                        | "source"
                        | "sourceComponent"
                        | "bindValues"
                        | "implicitWidth"
                        | "implicitHeight"
                )
        })
        .map(|property| property.name.clone())
        .collect()
}

fn update_bound_size(engine: &mut Engine, bc: ObjectId, reg: &AdvReg) {
    let item = reg
        .borrow()
        .bounds
        .get(&bc)
        .and_then(|state| state.item);
    let (mut width, mut height) = (0.0, 0.0);
    if let Some(item) = item.filter(|id| engine.object(*id).is_some()) {
        let read = |engine: &Engine, name: &str| -> f64 {
            engine
                .get_property(item, name)
                .ok()
                .and_then(|value| value.as_f64())
                .unwrap_or(0.0)
        };
        let implicit_w = read(engine, "implicitWidth");
        let implicit_h = read(engine, "implicitHeight");
        width = if implicit_w > 0.0 { implicit_w } else { read(engine, "width") };
        height = if implicit_h > 0.0 { implicit_h } else { read(engine, "height") };
    }
    let _ = set_property_changed(engine, bc, "implicitWidth", QmlValue::Number(width));
    let _ = set_property_changed(engine, bc, "implicitHeight", QmlValue::Number(height));
}

fn sync_bound_values(engine: &mut Engine, bc: ObjectId, reg: &AdvReg) {
    let item = reg
        .borrow()
        .bounds
        .get(&bc)
        .and_then(|state| state.item);
    let Some(item) = item.filter(|id| engine.object(*id).is_some()) else {
        return;
    };
    let bind_values = engine
        .get_property(bc, "bindValues")
        .ok()
        .map(|value| value.is_truthy())
        .unwrap_or(true);
    let props = bound_user_properties(engine, bc);
    let mut to_listen = Vec::new();
    let listen_item = {
        let mut state = reg.borrow_mut();
        if let Some(bound) = state.bounds.get_mut(&bc) {
            for name in &props {
                if bound.bound_props.insert(name.clone()) {
                    to_listen.push(name.clone());
                }
            }
            if bound.listened_item != Some(item) {
                bound.listened_item = Some(item);
                true
            } else {
                false
            }
        } else {
            false
        }
    };
    for name in to_listen {
        let reg_listener = reg.clone();
        let prop = name.clone();
        engine.register_native_property_listener(
            bc,
            &name,
            move |engine, object, _name, _value| {
                let bind = engine
                    .get_property(object, "bindValues")
                    .ok()
                    .map(|value| value.is_truthy())
                    .unwrap_or(true);
                if !bind {
                    return;
                }
                let item = reg_listener
                    .borrow()
                    .bounds
                    .get(&object)
                    .and_then(|state| state.item);
                let Some(item) = item else { return };
                let writable = engine
                    .object(item)
                    .and_then(|obj| obj.property(&prop))
                    .map(|property| !property.readonly);
                if writable != Some(true) {
                    return;
                }
                if let Ok(value) = engine.get_property(object, &prop) {
                    let _ = engine.set_property(item, &prop, value);
                }
            },
        );
    }
    if listen_item {
        for prop in ["width", "height", "implicitWidth", "implicitHeight"] {
            let reg_listener = reg.clone();
            engine.register_native_property_listener(
                item,
                prop,
                move |engine, _object, _name, _value| {
                    let owners: Vec<ObjectId> = {
                        let state = reg_listener.borrow();
                        state
                            .bounds
                            .iter()
                            .filter(|(_, st)| st.item == Some(item))
                            .map(|(id, _)| *id)
                            .collect()
                    };
                    for owner in owners {
                        update_bound_size(engine, owner, &reg_listener);
                    }
                },
            );
        }
    }
    if bind_values {
        for name in props {
            let writable = engine
                .object(item)
                .and_then(|obj| obj.property(&name))
                .map(|property| !property.readonly);
            if writable != Some(true) {
                continue;
            }
            if let Ok(value) = engine.get_property(bc, &name) {
                let _ = engine.set_property(item, &name, value);
            }
        }
    }
}

fn destroy_bound_content(engine: &mut Engine, bc: ObjectId, reg: &AdvReg) {
    let (item, loader) = {
        let state = reg.borrow();
        state
            .bounds
            .get(&bc)
            .map(|st| (st.item, st.loader))
            .unwrap_or((None, None))
    };
    if let Some(item) = item {
        if item != bc && engine.object(item).is_some() {
            engine.destroy_object(item);
        }
    }
    if let Some(loader) = loader {
        if loader != bc && engine.object(loader).is_some() {
            engine.destroy_object(loader);
        }
    }
    if let Some(state) = reg.borrow_mut().bounds.get_mut(&bc) {
        state.item = None;
        state.loader = None;
        state.loaded_key = None;
        state.bound_props.clear();
        state.listened_item = None;
    }
    let _ = set_property_changed(engine, bc, "item", QmlValue::Null);
}

fn process_bounds(engine: &mut Engine, reg: &AdvReg, changed: &mut bool, retry: &mut bool) {
    let ids: Vec<ObjectId> = reg.borrow().bounds.keys().copied().collect();
    for bc in ids {
        if engine.object(bc).is_none() {
            continue;
        }
        let was_pending = {
            let mut state = reg.borrow_mut();
            let Some(bound) = state.bounds.get_mut(&bc) else {
                continue;
            };
            let pending = bound.pending;
            bound.pending = false;
            pending
        };
        let source_component = engine
            .get_property(bc, "sourceComponent")
            .ok()
            .and_then(|value| value.as_object())
            .filter(|id| engine.type_name(*id) == Some("Component"));
        let source = engine
            .get_property(bc, "source")
            .ok()
            .map(|value| value.to_js_string())
            .unwrap_or_default();
        let desired = if let Some(component) = source_component {
            Some(BoundKey::Component(component))
        } else if !source.trim().is_empty() {
            Some(BoundKey::Source(source.trim().to_string()))
        } else {
            None
        };
        let current_key = reg
            .borrow()
            .bounds
            .get(&bc)
            .and_then(|st| st.loaded_key.clone());
        if desired != current_key {
            if current_key.is_some() {
                destroy_bound_content(engine, bc, reg);
            }
            match &desired {
                Some(BoundKey::Component(component)) => {
                    match engine.create_object_from_component(*component, Some(bc), None) {
                        Ok(item) => {
                            let _ = engine.set_property(bc, "item", QmlValue::Object(item));
                            if let Some(st) = reg.borrow_mut().bounds.get_mut(&bc) {
                                st.item = Some(item);
                                st.loaded_key = Some(BoundKey::Component(*component));
                            }
                            sync_bound_values(engine, bc, reg);
                            update_bound_size(engine, bc, reg);
                            let _ = engine.emit_signal_now(bc, "loaded", Vec::new());
                            let _ = changed;
                        }
                        Err(error) => {
                            engine.add_native_property(
                                bc,
                                "errorString",
                                PropertyKind::String,
                                QmlValue::String(error.to_string()),
                                true,
                            );
                            let _ = engine.set_property(
                                bc,
                                "errorString",
                                QmlValue::String(error.to_string()),
                            );
                        }
                    }
                }
                Some(BoundKey::Source(path)) => {
                    ensure_bound_loader(engine, bc, reg, path);
                    let loader = reg
                        .borrow()
                        .bounds
                        .get(&bc)
                        .and_then(|st| st.loader);
                    let loaded_item = loader.and_then(|loader| {
                        engine
                            .get_property(loader, "item")
                            .ok()
                            .and_then(|value| value.as_object())
                    });
                    if let Some(item) = loaded_item {
                        if let Some(loader) = loader {
                            if let Some(loader_obj) = engine.object_mut(loader) {
                                loader_obj.children.retain(|child| *child != item);
                            }
                        }
                        if let Some(item_obj) = engine.object_mut(item) {
                            item_obj.parent = Some(bc);
                        }
                        if let Some(bc_obj) = engine.object_mut(bc) {
                            if !bc_obj.children.contains(&item) {
                                bc_obj.children.push(item);
                            }
                        }
                        let _ = engine.set_property(bc, "item", QmlValue::Object(item));
                        if let Some(st) = reg.borrow_mut().bounds.get_mut(&bc) {
                            st.item = Some(item);
                            st.loaded_key = Some(BoundKey::Source(path.clone()));
                        }
                        sync_bound_values(engine, bc, reg);
                        update_bound_size(engine, bc, reg);
                        let _ = engine.emit_signal_now(bc, "loaded", Vec::new());
                        let _ = changed;
                    } else {
                        if let Some(st) = reg.borrow_mut().bounds.get_mut(&bc) {
                            st.pending = true;
                        }
                        *retry = true;
                    }
                }
                None => {
                    let _ = set_property_changed(engine, bc, "implicitWidth", QmlValue::Number(0.0));
                    let _ = set_property_changed(engine, bc, "implicitHeight", QmlValue::Number(0.0));
                }
            }
        } else if reg.borrow().bounds.get(&bc).and_then(|st| st.item).is_some() {
            if was_pending {
                sync_bound_values(engine, bc, reg);
            }
            update_bound_size(engine, bc, reg);
        }
    }
}

// ---------------------------------------------------------------------------
// TransformWatcher
// ---------------------------------------------------------------------------

#[derive(Clone, Copy)]
struct Affine {
    m11: f64,
    m12: f64,
    m21: f64,
    m22: f64,
    tx: f64,
    ty: f64,
}

impl Affine {
    fn identity() -> Self {
        Self {
            m11: 1.0,
            m12: 0.0,
            m21: 0.0,
            m22: 1.0,
            tx: 0.0,
            ty: 0.0,
        }
    }

    fn mul(self, rhs: Affine) -> Affine {
        Affine {
            m11: self.m11 * rhs.m11 + self.m12 * rhs.m21,
            m12: self.m11 * rhs.m12 + self.m12 * rhs.m22,
            m21: self.m21 * rhs.m11 + self.m22 * rhs.m21,
            m22: self.m21 * rhs.m12 + self.m22 * rhs.m22,
            tx: self.m11 * rhs.tx + self.m12 * rhs.ty + self.tx,
            ty: self.m21 * rhs.tx + self.m22 * rhs.ty + self.ty,
        }
    }

    fn inverse(self) -> Option<Affine> {
        let det = self.m11 * self.m22 - self.m12 * self.m21;
        if det.abs() < 1e-12 {
            return None;
        }
        let inv = 1.0 / det;
        let m11 = self.m22 * inv;
        let m12 = -self.m12 * inv;
        let m21 = -self.m21 * inv;
        let m22 = self.m11 * inv;
        Some(Affine {
            m11,
            m12,
            m21,
            m22,
            tx: -(m11 * self.tx + m12 * self.ty),
            ty: -(m21 * self.tx + m22 * self.ty),
        })
    }
}

fn empty_transform_map() -> BTreeMap<String, QmlValue> {
    let mut map = BTreeMap::new();
    for (key, value) in [
        ("x", 0.0),
        ("y", 0.0),
        ("width", 0.0),
        ("height", 0.0),
        ("scale", 1.0),
        ("rotation", 0.0),
        ("m11", 1.0),
        ("m12", 0.0),
        ("m21", 0.0),
        ("m22", 1.0),
        ("tx", 0.0),
        ("ty", 0.0),
        ("dx", 0.0),
        ("dy", 0.0),
        ("inverseX", 0.0),
        ("inverseY", 0.0),
        ("inverseScale", 1.0),
    ] {
        map.insert(key.to_string(), QmlValue::Number(value));
    }
    map
}

fn item_number(engine: &Engine, item: ObjectId, name: &str, default: f64) -> f64 {
    engine
        .get_property(item, name)
        .ok()
        .and_then(|value| value.as_f64())
        .unwrap_or(default)
}

fn item_local_transform(engine: &Engine, item: ObjectId) -> Affine {
    let x = item_number(engine, item, "x", 0.0);
    let y = item_number(engine, item, "y", 0.0);
    let scale = item_number(engine, item, "scale", 1.0);
    let rotation = item_number(engine, item, "rotation", 0.0);
    let radians = rotation.to_radians();
    let cos = radians.cos();
    let sin = radians.sin();
    Affine {
        m11: scale * cos,
        m12: -scale * sin,
        m21: scale * sin,
        m22: scale * cos,
        tx: x,
        ty: y,
    }
}

fn item_chain_to(engine: &Engine, item: ObjectId, ancestor: Option<ObjectId>) -> Vec<ObjectId> {
    let mut chain = Vec::new();
    let mut cursor = Some(item);
    let mut guard = 0;
    while let Some(current) = cursor {
        if Some(current) == ancestor {
            break;
        }
        chain.push(current);
        cursor = engine.parent(current);
        guard += 1;
        if guard > 256 {
            break;
        }
    }
    chain.reverse();
    chain
}

fn find_common_ancestor(engine: &Engine, a: ObjectId, b: ObjectId) -> Option<ObjectId> {
    let mut a_ancestors = Vec::new();
    let mut cursor = Some(a);
    let mut guard = 0;
    while let Some(id) = cursor {
        a_ancestors.push(id);
        cursor = engine.parent(id);
        guard += 1;
        if guard > 256 {
            break;
        }
    }
    cursor = Some(b);
    guard = 0;
    while let Some(id) = cursor {
        if a_ancestors.contains(&id) {
            return Some(id);
        }
        cursor = engine.parent(id);
        guard += 1;
        if guard > 256 {
            break;
        }
    }
    None
}

fn chain_absolute(engine: &Engine, item: ObjectId, ancestor: Option<ObjectId>) -> Affine {
    let chain = item_chain_to(engine, item, ancestor);
    let mut result = Affine::identity();
    for id in chain {
        result = result.mul(item_local_transform(engine, id));
    }
    result
}

fn compute_watcher_map(
    engine: &Engine,
    a: Option<ObjectId>,
    b: Option<ObjectId>,
    common_parent: Option<ObjectId>,
) -> BTreeMap<String, QmlValue> {
    let mut map = empty_transform_map();
    let (Some(a), Some(b)) = (a, b) else {
        return map;
    };
    if engine.object(a).is_none() || engine.object(b).is_none() {
        return map;
    }
    let common = common_parent
        .filter(|id| engine.object(*id).is_some())
        .or_else(|| find_common_ancestor(engine, a, b));
    let abs_a = chain_absolute(engine, a, common);
    let abs_b = chain_absolute(engine, b, common);
    let transform = match abs_b.inverse() {
        Some(inv_b) => inv_b.mul(abs_a),
        None => return map,
    };
    let scale_a = (abs_a.m11 * abs_a.m11 + abs_a.m21 * abs_a.m21).sqrt();
    let scale_b = (abs_b.m11 * abs_b.m11 + abs_b.m21 * abs_b.m21).sqrt();
    let scale = if scale_b.abs() > 1e-12 {
        scale_a / scale_b
    } else {
        1.0
    };
    let rotation = transform.m21.atan2(transform.m11).to_degrees();
    let width = item_number(engine, a, "width", 0.0) * scale;
    let height = item_number(engine, a, "height", 0.0) * scale;
    let inverse_scale = if scale.abs() > 1e-12 { 1.0 / scale } else { 1.0 };
    for (key, value) in [
        ("x", transform.tx),
        ("y", transform.ty),
        ("width", width),
        ("height", height),
        ("scale", scale),
        ("rotation", rotation),
        ("m11", transform.m11),
        ("m12", transform.m12),
        ("m21", transform.m21),
        ("m22", transform.m22),
        ("tx", transform.tx),
        ("ty", transform.ty),
        ("dx", transform.tx),
        ("dy", transform.ty),
        ("inverseX", -transform.tx * inverse_scale),
        ("inverseY", -transform.ty * inverse_scale),
        ("inverseScale", inverse_scale),
    ] {
        if value.is_finite() {
            map.insert(key.to_string(), QmlValue::Number(value));
        }
    }
    map
}

fn register_watcher_property_listener(
    engine: &mut Engine,
    item: ObjectId,
    property: &str,
    watcher: ObjectId,
    reg: &AdvReg,
) {
    let key = (item, property.to_string());
    let insert = {
        let mut state = reg.borrow_mut();
        state
            .watchers
            .get_mut(&watcher)
            .map(|st| st.watched.insert(key.clone()))
            .unwrap_or(false)
    };
    if !insert {
        return;
    }
    let reg_listener = reg.clone();
    engine.register_native_property_listener(item, property, move |engine, _object, _name, _v| {
        refresh_watcher(engine, watcher, &reg_listener);
    });
}

fn refresh_watcher(engine: &mut Engine, watcher: ObjectId, reg: &AdvReg) {
    if engine.object(watcher).is_none() {
        return;
    }
    if !reg.borrow().watchers.contains_key(&watcher) {
        return;
    }
    let a = engine
        .get_property(watcher, "a")
        .ok()
        .and_then(|value| value.as_object());
    let b = engine
        .get_property(watcher, "b")
        .ok()
        .and_then(|value| value.as_object());
    let common_parent = engine
        .get_property(watcher, "commonParent")
        .ok()
        .and_then(|value| value.as_object());

    // Register listeners on both chains so any ancestor transform change
    // recomputes the map immediately.
    let mut watched_items = Vec::new();
    let common = common_parent
        .filter(|id| engine.object(*id).is_some())
        .or_else(|| match (a, b) {
            (Some(a), Some(b)) => find_common_ancestor(engine, a, b),
            _ => None,
        });
    for item in [a, b].into_iter().flatten() {
        for id in item_chain_to(engine, item, common) {
            if !watched_items.contains(&id) {
                watched_items.push(id);
            }
        }
    }
    for item in watched_items {
        for property in ["x", "y", "width", "height", "scale", "rotation"] {
            register_watcher_property_listener(engine, item, property, watcher, reg);
        }
    }

    let map = compute_watcher_map(engine, a, b, common_parent);
    let _ = set_property_changed(engine, watcher, "transform", QmlValue::Map(map));
}

fn process_watchers(engine: &mut Engine, reg: &AdvReg, changed: &mut bool) {
    let ids: Vec<ObjectId> = reg.borrow().watchers.keys().copied().collect();
    for watcher in ids {
        if engine.object(watcher).is_none() {
            continue;
        }
        refresh_watcher(engine, watcher, reg);
        // set_property_changed sets changed only indirectly; detect explicit map
        let _ = changed;
    }
}

// ---------------------------------------------------------------------------
// EasingCurve
// ---------------------------------------------------------------------------

fn easing_entries() -> Vec<(&'static str, f64)> {
    vec![
        ("Linear", 0.0),
        ("InQuad", 1.0),
        ("OutQuad", 2.0),
        ("InOutQuad", 3.0),
        ("InCubic", 4.0),
        ("OutCubic", 5.0),
        ("InOutCubic", 6.0),
        ("InQuart", 7.0),
        ("OutQuart", 8.0),
        ("InOutQuart", 9.0),
        ("InQuint", 10.0),
        ("OutQuint", 11.0),
        ("InOutQuint", 12.0),
        ("InSine", 13.0),
        ("OutSine", 14.0),
        ("InOutSine", 15.0),
        ("InExpo", 16.0),
        ("OutExpo", 17.0),
        ("InOutExpo", 18.0),
        ("InElastic", 19.0),
        ("OutElastic", 20.0),
        ("InOutElastic", 21.0),
        ("InBack", 22.0),
        ("OutBack", 23.0),
        ("InOutBack", 24.0),
        ("InCirc", 25.0),
        ("OutCirc", 26.0),
        ("InOutCirc", 27.0),
        ("InBounce", 28.0),
        ("OutBounce", 29.0),
        ("InOutBounce", 30.0),
        // OutIn variants (kept after the core list).
        ("OutInQuad", 31.0),
        ("OutInCubic", 32.0),
        ("OutInQuart", 33.0),
        ("OutInQuint", 34.0),
        ("OutInSine", 35.0),
        ("OutInExpo", 36.0),
        ("OutInCirc", 37.0),
        ("OutInElastic", 38.0),
        ("OutInBack", 39.0),
        ("OutInBounce", 40.0),
        ("Cosine", 41.0),
    ]
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum CurveKind {
    Linear,
    Power(u32, Phase),
    Sine(Phase),
    Expo(Phase),
    Circ(Phase),
    Elastic(Phase),
    Back(Phase),
    Bounce(Phase),
    Cosine,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Phase {
    In,
    Out,
    InOut,
    OutIn,
}

fn curve_from_name(name: &str) -> Option<CurveKind> {
    let normalized: String = name
        .chars()
        .filter(|ch| !matches!(ch, '-' | '_' | ' '))
        .collect::<String>()
        .to_ascii_lowercase();
    if normalized == "linear" {
        return Some(CurveKind::Linear);
    }
    if normalized == "cosine" || normalized == "cosinesine" {
        return Some(CurveKind::Cosine);
    }
    let families = [
        ("quad", 2),
        ("cubic", 3),
        ("quart", 4),
        ("quint", 5),
    ];
    for (family, power) in families {
        for (prefix, phase) in [
            ("inout", Phase::InOut),
            ("outin", Phase::OutIn),
            ("in", Phase::In),
            ("out", Phase::Out),
        ] {
            if normalized == format!("{prefix}{family}") {
                return Some(CurveKind::Power(power, phase));
            }
        }
    }
    let phases = [
        ("inout", Phase::InOut),
        ("outin", Phase::OutIn),
        ("in", Phase::In),
        ("out", Phase::Out),
    ];
    let kinds: &[(&str, fn(Phase) -> CurveKind)] = &[
        ("sine", |p| CurveKind::Sine(p)),
        ("expo", |p| CurveKind::Expo(p)),
        ("circ", |p| CurveKind::Circ(p)),
        ("elastic", |p| CurveKind::Elastic(p)),
        ("back", |p| CurveKind::Back(p)),
        ("bounce", |p| CurveKind::Bounce(p)),
    ];
    for (family, make) in kinds {
        for (prefix, phase) in phases {
            if normalized == format!("{prefix}{family}") {
                return Some(make(phase));
            }
        }
    }
    None
}

fn curve_from_number(value: f64) -> CurveKind {
    let index = value.round() as i64;
    match index {
        0 => CurveKind::Linear,
        1 => CurveKind::Power(2, Phase::In),
        2 => CurveKind::Power(2, Phase::Out),
        3 => CurveKind::Power(2, Phase::InOut),
        4 => CurveKind::Power(3, Phase::In),
        5 => CurveKind::Power(3, Phase::Out),
        6 => CurveKind::Power(3, Phase::InOut),
        7 => CurveKind::Power(4, Phase::In),
        8 => CurveKind::Power(4, Phase::Out),
        9 => CurveKind::Power(4, Phase::InOut),
        10 => CurveKind::Power(5, Phase::In),
        11 => CurveKind::Power(5, Phase::Out),
        12 => CurveKind::Power(5, Phase::InOut),
        13 => CurveKind::Sine(Phase::In),
        14 => CurveKind::Sine(Phase::Out),
        15 => CurveKind::Sine(Phase::InOut),
        16 => CurveKind::Expo(Phase::In),
        17 => CurveKind::Expo(Phase::Out),
        18 => CurveKind::Expo(Phase::InOut),
        19 => CurveKind::Elastic(Phase::In),
        20 => CurveKind::Elastic(Phase::Out),
        21 => CurveKind::Elastic(Phase::InOut),
        22 => CurveKind::Back(Phase::In),
        23 => CurveKind::Back(Phase::Out),
        24 => CurveKind::Back(Phase::InOut),
        25 => CurveKind::Circ(Phase::In),
        26 => CurveKind::Circ(Phase::Out),
        27 => CurveKind::Circ(Phase::InOut),
        28 => CurveKind::Bounce(Phase::In),
        29 => CurveKind::Bounce(Phase::Out),
        30 => CurveKind::Bounce(Phase::InOut),
        31 => CurveKind::Power(2, Phase::OutIn),
        32 => CurveKind::Power(3, Phase::OutIn),
        33 => CurveKind::Power(4, Phase::OutIn),
        34 => CurveKind::Power(5, Phase::OutIn),
        35 => CurveKind::Sine(Phase::OutIn),
        36 => CurveKind::Expo(Phase::OutIn),
        37 => CurveKind::Circ(Phase::OutIn),
        38 => CurveKind::Elastic(Phase::OutIn),
        39 => CurveKind::Back(Phase::OutIn),
        40 => CurveKind::Bounce(Phase::OutIn),
        41 => CurveKind::Cosine,
        _ => CurveKind::Linear,
    }
}

fn curve_from_value(value: &QmlValue) -> CurveKind {
    match value {
        QmlValue::Number(number) => curve_from_number(*number),
        QmlValue::String(text) => {
            if let Some(kind) = curve_from_name(text) {
                kind
            } else if let Ok(number) = text.trim().parse::<f64>() {
                curve_from_number(number)
            } else {
                CurveKind::Linear
            }
        }
        QmlValue::Map(map) => {
            if let Some(inner) = map.get("type").or_else(|| map.get("curve")) {
                curve_from_value(inner)
            } else {
                CurveKind::Linear
            }
        }
        _ => CurveKind::Linear,
    }
}

fn ease_power(t: f64, power: u32, phase: Phase) -> f64 {
    let p = power as i32;
    let in_fn = |x: f64| x.powi(p);
    let out_fn = |x: f64| 1.0 - (1.0 - x).powi(p);
    match phase {
        Phase::In => in_fn(t),
        Phase::Out => out_fn(t),
        Phase::InOut => {
            if t < 0.5 {
                0.5 * in_fn(2.0 * t)
            } else {
                0.5 + 0.5 * out_fn(2.0 * t - 1.0)
            }
        }
        Phase::OutIn => {
            if t < 0.5 {
                0.5 * out_fn(2.0 * t)
            } else {
                0.5 + 0.5 * in_fn(2.0 * t - 1.0)
            }
        }
    }
}

fn ease_sine(t: f64, phase: Phase) -> f64 {
    let in_fn = |x: f64| 1.0 - (x * std::f64::consts::FRAC_PI_2).cos();
    let out_fn = |x: f64| (x * std::f64::consts::FRAC_PI_2).sin();
    match phase {
        Phase::In => in_fn(t),
        Phase::Out => out_fn(t),
        Phase::InOut => -(std::f64::consts::PI * t).cos() / 2.0 + 0.5,
        Phase::OutIn => {
            if t < 0.5 {
                0.5 * out_fn(2.0 * t)
            } else {
                0.5 + 0.5 * in_fn(2.0 * t - 1.0)
            }
        }
    }
}

fn ease_expo(t: f64, phase: Phase) -> f64 {
    let in_fn = |x: f64| {
        if x <= 0.0 {
            0.0
        } else if x >= 1.0 {
            1.0
        } else {
            2.0f64.powf(10.0 * x - 10.0)
        }
    };
    let out_fn = |x: f64| {
        if x <= 0.0 {
            0.0
        } else if x >= 1.0 {
            1.0
        } else {
            1.0 - 2.0f64.powf(-10.0 * x)
        }
    };
    match phase {
        Phase::In => in_fn(t),
        Phase::Out => out_fn(t),
        Phase::InOut => {
            if t < 0.5 {
                0.5 * in_fn(2.0 * t)
            } else {
                0.5 + 0.5 * out_fn(2.0 * t - 1.0)
            }
        }
        Phase::OutIn => {
            if t < 0.5 {
                0.5 * out_fn(2.0 * t)
            } else {
                0.5 + 0.5 * in_fn(2.0 * t - 1.0)
            }
        }
    }
}

fn ease_circ(t: f64, phase: Phase) -> f64 {
    let in_fn = |x: f64| 1.0 - (1.0 - x * x).max(0.0).sqrt();
    let out_fn = |x: f64| (1.0 - (x - 1.0) * (x - 1.0)).max(0.0).sqrt();
    match phase {
        Phase::In => in_fn(t),
        Phase::Out => out_fn(t),
        Phase::InOut => {
            if t < 0.5 {
                0.5 * in_fn(2.0 * t)
            } else {
                0.5 + 0.5 * out_fn(2.0 * t - 1.0)
            }
        }
        Phase::OutIn => {
            if t < 0.5 {
                0.5 * out_fn(2.0 * t)
            } else {
                0.5 + 0.5 * in_fn(2.0 * t - 1.0)
            }
        }
    }
}

fn ease_elastic(t: f64, phase: Phase) -> f64 {
    let c4 = 2.0 * std::f64::consts::PI / 3.0;
    let in_fn = |x: f64| {
        if x <= 0.0 {
            0.0
        } else if x >= 1.0 {
            1.0
        } else {
            -(2.0f64.powf(10.0 * x - 10.0)) * ((x * 10.0 - 10.75) * c4).sin()
        }
    };
    let out_fn = |x: f64| {
        if x <= 0.0 {
            0.0
        } else if x >= 1.0 {
            1.0
        } else {
            2.0f64.powf(-10.0 * x) * ((x * 10.0 - 0.75) * c4).sin() + 1.0
        }
    };
    match phase {
        Phase::In => in_fn(t),
        Phase::Out => out_fn(t),
        Phase::InOut => {
            if t < 0.5 {
                0.5 * in_fn(2.0 * t)
            } else {
                0.5 + 0.5 * out_fn(2.0 * t - 1.0)
            }
        }
        Phase::OutIn => {
            if t < 0.5 {
                0.5 * out_fn(2.0 * t)
            } else {
                0.5 + 0.5 * in_fn(2.0 * t - 1.0)
            }
        }
    }
}

fn ease_back(t: f64, phase: Phase) -> f64 {
    let c1 = 1.70158;
    let in_fn = |x: f64| {
        let c3 = c1 + 1.0;
        c3 * x * x * x - c1 * x * x
    };
    let out_fn = |x: f64| {
        let c3 = c1 + 1.0;
        1.0 + c3 * (x - 1.0).powi(3) + c1 * (x - 1.0).powi(2)
    };
    match phase {
        Phase::In => in_fn(t),
        Phase::Out => out_fn(t),
        Phase::InOut => {
            if t < 0.5 {
                0.5 * in_fn(2.0 * t)
            } else {
                0.5 + 0.5 * out_fn(2.0 * t - 1.0)
            }
        }
        Phase::OutIn => {
            if t < 0.5 {
                0.5 * out_fn(2.0 * t)
            } else {
                0.5 + 0.5 * in_fn(2.0 * t - 1.0)
            }
        }
    }
}

fn bounce_out_local(t: f64) -> f64 {
    let n1 = 7.5625;
    let d1 = 2.75;
    if t < 1.0 / d1 {
        n1 * t * t
    } else if t < 2.0 / d1 {
        let t = t - 1.5 / d1;
        n1 * t * t + 0.75
    } else if t < 2.5 / d1 {
        let t = t - 2.25 / d1;
        n1 * t * t + 0.9375
    } else {
        let t = t - 2.625 / d1;
        n1 * t * t + 0.984375
    }
}

fn ease_bounce(t: f64, phase: Phase) -> f64 {
    let in_fn = |x: f64| 1.0 - bounce_out_local(1.0 - x);
    let out_fn = |x: f64| bounce_out_local(x);
    match phase {
        Phase::In => in_fn(t),
        Phase::Out => out_fn(t),
        Phase::InOut => {
            if t < 0.5 {
                0.5 * in_fn(2.0 * t)
            } else {
                0.5 + 0.5 * out_fn(2.0 * t - 1.0)
            }
        }
        Phase::OutIn => {
            if t < 0.5 {
                0.5 * out_fn(2.0 * t)
            } else {
                0.5 + 0.5 * in_fn(2.0 * t - 1.0)
            }
        }
    }
}

fn evaluate_curve(value: &QmlValue, x: f64) -> f64 {
    let t = if x.is_finite() { x.clamp(0.0, 1.0) } else { 0.0 };
    let kind = curve_from_value(value);
    if t <= 0.0 {
        return 0.0;
    }
    if t >= 1.0 {
        return 1.0;
    }
    match kind {
        CurveKind::Linear => t,
        CurveKind::Power(power, phase) => ease_power(t, power, phase),
        CurveKind::Sine(phase) => ease_sine(t, phase),
        CurveKind::Expo(phase) => ease_expo(t, phase),
        CurveKind::Circ(phase) => ease_circ(t, phase),
        CurveKind::Elastic(phase) => ease_elastic(t, phase),
        CurveKind::Back(phase) => ease_back(t, phase),
        CurveKind::Bounce(phase) => ease_bounce(t, phase),
        CurveKind::Cosine => -(std::f64::consts::PI * t).cos() / 2.0 + 0.5,
    }
}

fn map_f64(map: &BTreeMap<String, QmlValue>, key: &str) -> Option<f64> {
    map.get(key).and_then(QmlValue::as_f64)
}

fn map_point(map: &BTreeMap<String, QmlValue>, key: &str) -> f64 {
    map_f64(map, key).unwrap_or(0.0)
}

fn lerp(a: f64, b: f64, progress: f64) -> f64 {
    a + (b - a) * progress
}

fn interpolate_value(value: &QmlValue, x: f64, a: &QmlValue, b: &QmlValue) -> QmlValue {
    let progress = evaluate_curve(value, x);
    match (a, b) {
        (QmlValue::Number(a), QmlValue::Number(b)) => {
            QmlValue::Number(lerp(*a, *b, progress))
        }
        (QmlValue::Map(a), QmlValue::Map(b)) => {
            let is_rect = a.contains_key("width")
                || a.contains_key("height")
                || b.contains_key("width")
                || b.contains_key("height");
            let mut out = BTreeMap::new();
            let keys: &[&str] = if is_rect {
                &["x", "y", "width", "height"]
            } else {
                &["x", "y"]
            };
            for key in keys {
                out.insert(
                    (*key).to_string(),
                    QmlValue::Number(lerp(map_point(a, key), map_point(b, key), progress)),
                );
            }
            QmlValue::Map(out)
        }
        (QmlValue::Array(a), QmlValue::Array(b)) => QmlValue::Array(
            a.iter()
                .zip(b.iter())
                .map(|(a, b)| interpolate_value(value, x, a, b))
                .collect(),
        ),
        _ => {
            if progress >= 0.5 {
                b.clone()
            } else {
                a.clone()
            }
        }
    }
}

// ---------------------------------------------------------------------------
// ColorQuantizer
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug)]
struct Rgba {
    r: u8,
    g: u8,
    b: u8,
    a: u8,
}

struct DecodedImage {
    width: usize,
    height: usize,
    pixels: Vec<Rgba>,
}

fn quantizer_snapshot(
    engine: &Engine,
    object: ObjectId,
) -> (String, f64, [f64; 4], f64) {
    let source = engine
        .get_property(object, "source")
        .ok()
        .map(|value| value.to_js_string())
        .unwrap_or_default();
    let depth = engine
        .get_property(object, "depth")
        .ok()
        .and_then(|value| value.as_f64())
        .unwrap_or(2.0);
    let rect = engine
        .get_property(object, "imageRect")
        .ok()
        .and_then(|value| match value {
            QmlValue::Map(map) => Some([
                map_point(&map, "x"),
                map_point(&map, "y"),
                map_point(&map, "width"),
                map_point(&map, "height"),
            ]),
            _ => None,
        })
        .unwrap_or([0.0; 4]);
    let rescale = engine
        .get_property(object, "rescaleSize")
        .ok()
        .and_then(|value| value.as_f64())
        .unwrap_or(0.0);
    (source, depth, rect, rescale)
}

fn process_quantizers(
    engine: &mut Engine,
    shared: &SharedState,
    reg: &AdvReg,
    changed: &mut bool,
    retry: &mut bool,
) {
    let _ = retry;
    let ids: Vec<ObjectId> = reg.borrow().quantizers.keys().copied().collect();
    for object in ids {
        if engine.object(object).is_none() {
            continue;
        }
        let (source, depth, rect, rescale) = quantizer_snapshot(engine, object);
        let key = QuantizerKey {
            source: source.clone(),
            depth,
            image_rect: rect,
            rescale,
        };
        let same = reg
            .borrow()
            .quantizers
            .get(&object)
            .and_then(|st| st.last_key.as_ref())
            .is_some_and(|last| *last == key);
        if same {
            continue;
        }
        if let Some(st) = reg.borrow_mut().quantizers.get_mut(&object) {
            st.last_key = Some(key);
        }
        if source.trim().is_empty() {
            let empty = QmlValue::Array(Vec::new());
            if set_property_changed(engine, object, "colors", empty.clone()) {
                *changed = true;
            }
            continue;
        }
        let colors = match resolve_and_decode(
            engine,
            shared,
            &source,
            depth,
            rect,
            rescale,
        ) {
            Some(colors) => colors,
            None => Vec::new(),
        };
        let qml_colors: Vec<QmlValue> = colors
            .iter()
            .map(|color| QmlValue::String(format_color_value(*color)))
            .collect();
        let value = QmlValue::Array(qml_colors);
        if set_property_changed(engine, object, "colors", value.clone()) {
            *changed = true;
        }
        let _ = engine.emit_signal_now(object, "operationFinished", vec![value]);
        let _ = changed;
    }
}

fn format_color_value(color: Rgba) -> String {
    if color.a == 255 {
        format!("#{:02x}{:02x}{:02x}", color.r, color.g, color.b)
    } else {
        format!(
            "#{:02x}{:02x}{:02x}{:02x}",
            color.a, color.r, color.g, color.b
        )
    }
}

fn parse_color_rgba(text: &str) -> Option<Rgba> {
    let trimmed = text.trim().to_ascii_lowercase();
    let named = match trimmed.as_str() {
        "black" => Some((0, 0, 0, 255)),
        "white" => Some((255, 255, 255, 255)),
        "red" => Some((255, 0, 0, 255)),
        "green" => Some((0, 128, 0, 255)),
        "lime" => Some((0, 255, 0, 255)),
        "blue" => Some((0, 0, 255, 255)),
        "yellow" => Some((255, 255, 0, 255)),
        "cyan" | "aqua" => Some((0, 255, 255, 255)),
        "magenta" | "fuchsia" => Some((255, 0, 255, 255)),
        "gray" | "grey" => Some((128, 128, 128, 255)),
        "orange" => Some((255, 165, 0, 255)),
        "purple" => Some((128, 0, 128, 255)),
        "transparent" => Some((0, 0, 0, 0)),
        _ => None,
    };
    if let Some((r, g, b, a)) = named {
        return Some(Rgba { r, g, b, a });
    }
    let hex = trimmed.strip_prefix('#')?;
    let pair = |slice: &str| u8::from_str_radix(slice, 16).ok();
    let nibble = |index: usize| -> Option<u8> {
        let ch = hex.as_bytes().get(index)?;
        let value = (*ch as char).to_digit(16)? as u8;
        Some(value * 17)
    };
    match hex.len() {
        3 => Some(Rgba { r: nibble(0)?, g: nibble(1)?, b: nibble(2)?, a: 255 }),
        4 => Some(Rgba { a: nibble(0)?, r: nibble(1)?, g: nibble(2)?, b: nibble(3)? }),
        6 => Some(Rgba {
            r: pair(&hex[0..2])?,
            g: pair(&hex[2..4])?,
            b: pair(&hex[4..6])?,
            a: 255,
        }),
        8 => Some(Rgba {
            a: pair(&hex[0..2])?,
            r: pair(&hex[2..4])?,
            g: pair(&hex[4..6])?,
            b: pair(&hex[6..8])?,
        }),
        _ => None,
    }
}

fn decode_color_list(source: &str) -> Option<DecodedImage> {
    let trimmed = source.trim();
    let rest = if let Some(rest) = trimmed
        .strip_prefix("colors:")
        .or_else(|| trimmed.strip_prefix("palette:"))
    {
        rest
    } else if trimmed.starts_with('[') {
        if let Ok(serde_json::Value::Array(items)) = serde_json::from_str::<serde_json::Value>(trimmed) {
            let mut pixels = Vec::new();
            for item in items {
                if let Some(text) = item.as_str() {
                    if let Some(color) = parse_color_rgba(text) {
                        pixels.push(color);
                    }
                }
            }
            if pixels.is_empty() {
                return None;
            }
            return Some(DecodedImage {
                width: pixels.len(),
                height: 1,
                pixels,
            });
        }
        return None;
    } else if trimmed.starts_with('#') && trimmed.contains(',') {
        trimmed
    } else {
        return None;
    };
    let mut pixels = Vec::new();
    for token in rest.split([',', ';', ' ', '\n', '\t']) {
        let token = token.trim();
        if token.is_empty() {
            continue;
        }
        if let Some(color) = parse_color_rgba(token) {
            pixels.push(color);
        }
    }
    if pixels.is_empty() {
        None
    } else {
        Some(DecodedImage {
            width: pixels.len(),
            height: 1,
            pixels,
        })
    }
}

fn decode_base64(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut buffer: u32 = 0;
    let mut bits = 0u32;
    for ch in input.bytes() {
        let value = match ch {
            b'A'..=b'Z' => ch - b'A',
            b'a'..=b'z' => ch - b'a' + 26,
            b'0'..=b'9' => ch - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' | b'\n' | b'\r' | b' ' | b'\t' => continue,
            _ => return None,
        };
        buffer = (buffer << 6) | value as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buffer >> bits) & 0xff) as u8);
        }
    }
    Some(out)
}

fn percent_decode(input: &str) -> Vec<u8> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (
                (bytes[i + 1] as char).to_digit(16),
                (bytes[i + 2] as char).to_digit(16),
            ) {
                out.push((hi * 16 + lo) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    out
}

fn decode_data_url(source: &str) -> Option<Vec<u8>> {
    let rest = source.strip_prefix("data:")?;
    let (meta, payload) = rest.split_once(',')?;
    if meta.ends_with(";base64") {
        decode_base64(payload)
    } else {
        Some(percent_decode(payload))
    }
}

fn url_to_path(source: &str) -> String {
    let trimmed = source.trim();
    if let Some(rest) = trimmed.strip_prefix("file://") {
        percent_decode(rest).into_iter().map(|b| b as char).collect()
    } else if let Some(rest) = trimmed.strip_prefix("file:") {
        percent_decode(rest).into_iter().map(|b| b as char).collect()
    } else {
        trimmed.to_string()
    }
}

fn resolve_image_bytes(
    engine: &Engine,
    shared: &SharedState,
    source: &str,
) -> Option<Vec<u8>> {
    let trimmed = source.trim();
    if trimmed.starts_with("data:") {
        return decode_data_url(trimmed);
    }
    if let Some(image) = decode_color_list(trimmed) {
        return Some(encode_rgba_ppm(&image));
    }
    let path = url_to_path(trimmed);
    // Virtual files (RuntimeConfig::with_file / FileView writes).
    {
        let state = shared.borrow();
        if let Some(bytes) = state.files.get(&path) {
            return Some(bytes.clone());
        }
        if let Some(bytes) = state.files.get(trimmed) {
            return Some(bytes.clone());
        }
        if !path.starts_with('/') {
            let base = engine
                .current_base_dir()
                .or_else(|| engine.shell_root().map(|p| p.to_path_buf()));
            if let Some(base) = base {
                let joined = base.join(&path);
                let joined_str = joined.to_string_lossy().into_owned();
                if let Some(bytes) = state.files.get(&joined_str) {
                    return Some(bytes.clone());
                }
                if state.config.allow_real_reads {
                    if let Ok(bytes) = std::fs::read(&joined) {
                        return Some(bytes);
                    }
                }
            }
        }
        if state.config.allow_real_reads {
            if let Ok(bytes) = std::fs::read(Path::new(&path)) {
                return Some(bytes);
            }
        }
    }
    None
}

fn encode_rgba_ppm(image: &DecodedImage) -> Vec<u8> {
    let mut out = format!("P6\n{} {}\n255\n", image.width, image.height).into_bytes();
    for pixel in &image.pixels {
        out.push(pixel.r);
        out.push(pixel.g);
        out.push(pixel.b);
    }
    out
}

fn resolve_and_decode(
    engine: &Engine,
    shared: &SharedState,
    source: &str,
    depth: f64,
    image_rect: [f64; 4],
    rescale: f64,
) -> Option<Vec<Rgba>> {
    let bytes = resolve_image_bytes(engine, shared, source)?;
    let image = decode_image(&bytes)?;
    let cropped = apply_image_rect(image, image_rect);
    let rescaled = apply_rescale(cropped, rescale);
    Some(quantize_image(&rescaled, depth))
}

fn apply_image_rect(image: DecodedImage, rect: [f64; 4]) -> DecodedImage {
    let [rx, ry, rw, rh] = rect;
    if rw <= 0.0 || rh <= 0.0 || image.width == 0 || image.height == 0 {
        return image;
    }
    let x0 = rx.round().max(0.0) as usize;
    let y0 = ry.round().max(0.0) as usize;
    let x1 = ((rx + rw).round().max(0.0) as usize).min(image.width);
    let y1 = ((ry + rh).round().max(0.0) as usize).min(image.height);
    if x0 >= x1 || y0 >= y1 || x0 >= image.width || y0 >= image.height {
        return DecodedImage {
            width: 0,
            height: 0,
            pixels: Vec::new(),
        };
    }
    let width = x1 - x0;
    let height = y1 - y0;
    let mut pixels = Vec::with_capacity(width * height);
    for y in y0..y1 {
        for x in x0..x1 {
            pixels.push(image.pixels[y * image.width + x]);
        }
    }
    DecodedImage { width, height, pixels }
}

fn apply_rescale(image: DecodedImage, rescale: f64) -> DecodedImage {
    if rescale <= 0.0 || !rescale.is_finite() || image.width == 0 || image.height == 0 {
        return image;
    }
    let target = rescale.round().max(1.0) as usize;
    let max_dim = image.width.max(image.height);
    if max_dim == 0 {
        return image;
    }
    let (new_w, new_h) = if image.width >= image.height {
        (target, ((image.height as f64 * target as f64 / max_dim as f64).round() as usize).max(1))
    } else {
        (((image.width as f64 * target as f64 / max_dim as f64).round() as usize).max(1), target)
    };
    let mut pixels = Vec::with_capacity(new_w * new_h);
    for y in 0..new_h {
        let src_y = ((y as f64 + 0.5) * image.height as f64 / new_h as f64)
            .floor()
            .clamp(0.0, (image.height - 1) as f64) as usize;
        for x in 0..new_w {
            let src_x = ((x as f64 + 0.5) * image.width as f64 / new_w as f64)
                .floor()
                .clamp(0.0, (image.width - 1) as f64) as usize;
            pixels.push(image.pixels[src_y * image.width + src_x]);
        }
    }
    DecodedImage {
        width: new_w,
        height: new_h,
        pixels,
    }
}

#[derive(Clone)]
struct ColorBox {
    entries: Vec<(Rgba, u64)>,
    population: u64,
}

impl ColorBox {
    fn range(&self, channel: usize) -> (u8, u8, u8) {
        let mut min = 255u8;
        let mut max = 0u8;
        for (color, _) in &self.entries {
            let value = match channel {
                0 => color.r,
                1 => color.g,
                2 => color.b,
                _ => color.a,
            };
            min = min.min(value);
            max = max.max(value);
        }
        (min, max, max.saturating_sub(min))
    }

    fn widest_channel(&self) -> Option<(usize, u8)> {
        let mut best: Option<(usize, u8)> = None;
        for channel in 0..4 {
            let range = self.range(channel).2;
            if best.map(|(_, r)| range > r).unwrap_or(true) {
                best = Some((channel, range));
            }
        }
        best
    }

    fn average(&self) -> Rgba {
        let mut sum = [0u64; 5];
        for (color, count) in &self.entries {
            sum[0] += color.r as u64 * *count;
            sum[1] += color.g as u64 * *count;
            sum[2] += color.b as u64 * *count;
            sum[3] += color.a as u64 * *count;
            sum[4] += *count;
        }
        let pop = sum[4].max(1);
        Rgba {
            r: ((sum[0] as f64 / pop as f64).round() as u8).min(255),
            g: ((sum[1] as f64 / pop as f64).round() as u8).min(255),
            b: ((sum[2] as f64 / pop as f64).round() as u8).min(255),
            a: ((sum[3] as f64 / pop as f64).round() as u8).min(255),
        }
    }
}

fn quantize_image(image: &DecodedImage, depth: f64) -> Vec<Rgba> {
    if image.pixels.is_empty() {
        return Vec::new();
    }
    let depth_i = if depth.is_finite() { depth.round() as i32 } else { 2 };
    let max_colors = if depth_i <= 0 {
        1usize
    } else if depth_i >= 8 {
        256usize
    } else {
        1usize << depth_i
    };
    let mut histogram: BTreeMap<(u8, u8, u8, u8), u64> = BTreeMap::new();
    for pixel in &image.pixels {
        let key = (pixel.r, pixel.g, pixel.b, pixel.a);
        *histogram.entry(key).or_insert(0) += 1;
    }
    let mut entries: Vec<(Rgba, u64)> = histogram
        .into_iter()
        .map(|((r, g, b, a), count)| (Rgba { r, g, b, a }, count))
        .collect();
    if entries.len() <= max_colors {
        entries.sort_by(|a, b| {
            b.1.cmp(&a.1)
                .then_with(|| (a.0.r, a.0.g, a.0.b, a.0.a).cmp(&(b.0.r, b.0.g, b.0.b, b.0.a)))
        });
        return entries.into_iter().map(|(color, _)| color).collect();
    }
    let population = entries.iter().map(|(_, count)| *count).sum();
    let mut boxes = vec![ColorBox {
        entries,
        population,
    }];
    while boxes.len() < max_colors {
        // Pick splittable box with largest channel range, tie by population.
        let mut pick: Option<(usize, u8, u64)> = None;
        for (index, color_box) in boxes.iter().enumerate() {
            if color_box.entries.len() <= 1 {
                continue;
            }
            let Some((_, range)) = color_box.widest_channel() else {
                continue;
            };
            let candidate = (index, range, color_box.population);
            if pick
                .map(|(_, best_range, best_pop)| {
                    range > best_range || (range == best_range && color_box.population > best_pop)
                })
                .unwrap_or(true)
            {
                pick = Some(candidate);
            }
        }
        let Some((index, _, _)) = pick else {
            break;
        };
        let Some((channel, _)) = boxes[index].widest_channel() else {
            break;
        };
        let mut entries = boxes[index].entries.clone();
        entries.sort_by(|a, b| {
            let av = match channel {
                0 => a.0.r,
                1 => a.0.g,
                2 => a.0.b,
                _ => a.0.a,
            };
            let bv = match channel {
                0 => b.0.r,
                1 => b.0.g,
                2 => b.0.b,
                _ => b.0.a,
            };
            av.cmp(&bv).then_with(|| {
                (a.0.r, a.0.g, a.0.b, a.0.a).cmp(&(b.0.r, b.0.g, b.0.b, b.0.a))
            })
        });
        let total: u64 = entries.iter().map(|(_, count)| *count).sum();
        let half = total / 2;
        let mut split = 0usize;
        let mut accum = 0u64;
        for (i, (_, count)) in entries.iter().enumerate() {
            if i > 0 && accum + *count > half && i < entries.len() - 1 {
                split = i;
                break;
            }
            accum += *count;
            split = i + 1;
        }
        if split == 0 {
            split = 1;
        }
        if split >= entries.len() {
            split = entries.len() - 1;
        }
        let right_entries = entries.split_off(split);
        let left_pop: u64 = entries.iter().map(|(_, count)| *count).sum();
        let right_pop: u64 = right_entries.iter().map(|(_, count)| *count).sum();
        boxes[index] = ColorBox {
            entries,
            population: left_pop,
        };
        boxes.push(ColorBox {
            entries: right_entries,
            population: right_pop,
        });
    }
    let mut result: Vec<(Rgba, u64)> = boxes
        .iter()
        .map(|color_box| (color_box.average(), color_box.population))
        .collect();
    result.sort_by(|a, b| {
        b.1.cmp(&a.1)
            .then_with(|| (a.0.r, a.0.g, a.0.b, a.0.a).cmp(&(b.0.r, b.0.g, b.0.b, b.0.a)))
    });
    result.into_iter().map(|(color, _)| color).collect()
}

// ---- image format decoders ------------------------------------------------

fn decode_image(bytes: &[u8]) -> Option<DecodedImage> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return decode_png(bytes);
    }
    if bytes.starts_with(b"P6") || bytes.starts_with(b"P5") || bytes.starts_with(b"P3")
        || bytes.starts_with(b"P2") || bytes.starts_with(b"P1") || bytes.starts_with(b"P4")
        || bytes.starts_with(b"P7")
    {
        return decode_netpbm(bytes);
    }
    None
}

struct TokenReader<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> TokenReader<'a> {
    fn new(bytes: &'a [u8], pos: usize) -> Self {
        Self { bytes, pos }
    }

    fn skip_ws_comments(&mut self) {
        loop {
            while self.pos < self.bytes.len() && self.bytes[self.pos].is_ascii_whitespace() {
                self.pos += 1;
            }
            if self.pos < self.bytes.len() && self.bytes[self.pos] == b'#' {
                while self.pos < self.bytes.len() && self.bytes[self.pos] != b'\n' {
                    self.pos += 1;
                }
            } else {
                break;
            }
        }
    }

    fn token(&mut self) -> Option<String> {
        self.skip_ws_comments();
        let start = self.pos;
        while self.pos < self.bytes.len()
            && !self.bytes[self.pos].is_ascii_whitespace()
            && self.bytes[self.pos] != b'#'
        {
            self.pos += 1;
        }
        if self.pos == start {
            return None;
        }
        Some(String::from_utf8_lossy(&self.bytes[start..self.pos]).into_owned())
    }

    fn integer(&mut self) -> Option<usize> {
        self.token()?.parse::<usize>().ok()
    }
}

fn decode_netpbm(bytes: &[u8]) -> Option<DecodedImage> {
    if bytes.starts_with(b"P7") {
        return decode_pam(bytes);
    }
    let magic = bytes.get(0..2)?;
    let mut reader = TokenReader::new(bytes, 2);
    let width = reader.integer()?;
    let height = reader.integer()?;
    let maxval = if magic == b"P1" || magic == b"P4" {
        1
    } else {
        reader.integer()?
    };
    if width == 0 || height == 0 || maxval == 0 {
        return None;
    }
    let scale = |value: u32| -> u8 {
        if maxval == 1 {
            if value == 0 { 0 } else { 255 }
        } else {
            ((value.min(maxval as u32) as u64 * 255 + (maxval as u64 / 2)) / maxval as u64) as u8
        }
    };
    match magic {
        b"P3" => {
            let mut pixels = Vec::with_capacity(width * height);
            for _ in 0..width * height {
                let r = reader.integer()? as u32;
                let g = reader.integer()? as u32;
                let b = reader.integer()? as u32;
                pixels.push(Rgba {
                    r: scale(r),
                    g: scale(g),
                    b: scale(b),
                    a: 255,
                });
            }
            Some(DecodedImage { width, height, pixels })
        }
        b"P2" => {
            let mut pixels = Vec::with_capacity(width * height);
            for _ in 0..width * height {
                let v = scale(reader.integer()? as u32);
                pixels.push(Rgba { r: v, g: v, b: v, a: 255 });
            }
            Some(DecodedImage { width, height, pixels })
        }
        b"P1" => {
            let mut pixels = Vec::with_capacity(width * height);
            for _ in 0..width * height {
                let bit = reader.integer()?;
                let v = if bit == 0 { 255 } else { 0 };
                pixels.push(Rgba { r: v, g: v, b: v, a: 255 });
            }
            Some(DecodedImage { width, height, pixels })
        }
        b"P6" | b"P5" | b"P4" => {
            // Binary payload starts after exactly one whitespace byte.
            if reader.pos >= bytes.len() || !bytes[reader.pos].is_ascii_whitespace() {
                return None;
            }
            reader.pos += 1;
            let data = &bytes[reader.pos..];
            let mut pixels = Vec::with_capacity(width * height);
            match magic {
                b"P6" => {
                    let bytes_per = if maxval > 255 { 2 } else { 1 };
                    if data.len() < width * height * 3 * bytes_per {
                        return None;
                    }
                    let sample = |index: usize| -> u32 {
                        if bytes_per == 1 {
                            data[index] as u32
                        } else {
                            ((data[index * 2] as u32) << 8) | data[index * 2 + 1] as u32
                        }
                    };
                    for i in 0..width * height {
                        let r = sample(i * 3);
                        let g = sample(i * 3 + 1);
                        let b = sample(i * 3 + 2);
                        pixels.push(Rgba {
                            r: scale(r),
                            g: scale(g),
                            b: scale(b),
                            a: 255,
                        });
                    }
                }
                b"P5" => {
                    let bytes_per = if maxval > 255 { 2 } else { 1 };
                    if data.len() < width * height * bytes_per {
                        return None;
                    }
                    for i in 0..width * height {
                        let value = if bytes_per == 1 {
                            data[i] as u32
                        } else {
                            ((data[i * 2] as u32) << 8) | data[i * 2 + 1] as u32
                        };
                        let v = scale(value);
                        pixels.push(Rgba { r: v, g: v, b: v, a: 255 });
                    }
                }
                b"P4" => {
                    let row_bytes = (width + 7) / 8;
                    if data.len() < row_bytes * height {
                        return None;
                    }
                    for y in 0..height {
                        for x in 0..width {
                            let byte = data[y * row_bytes + x / 8];
                            let bit = (byte >> (7 - (x % 8))) & 1;
                            let v = if bit == 1 { 0 } else { 255 };
                            pixels.push(Rgba { r: v, g: v, b: v, a: 255 });
                        }
                    }
                }
                _ => {}
            }
            Some(DecodedImage { width, height, pixels })
        }
        _ => None,
    }
}

fn decode_pam(bytes: &[u8]) -> Option<DecodedImage> {
    let header_end = bytes
        .windows(7)
        .position(|window| window == b"ENDHDR\n")
        .or_else(|| bytes.windows(6).position(|window| window == b"ENDHDR"))?;
    let header = String::from_utf8_lossy(&bytes[2..header_end]);
    let mut width = 0usize;
    let mut height = 0usize;
    let mut depth = 0usize;
    let mut maxval = 255usize;
    for line in header.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut parts = line.split_whitespace();
        let key = parts.next().unwrap_or("");
        let value = parts.next().and_then(|v| v.parse::<usize>().ok());
        match key {
            "WIDTH" => width = value.unwrap_or(0),
            "HEIGHT" => height = value.unwrap_or(0),
            "DEPTH" => depth = value.unwrap_or(0),
            "MAXVAL" => maxval = value.unwrap_or(255),
            _ => {}
        }
    }
    if width == 0 || height == 0 || depth == 0 || maxval == 0 {
        return None;
    }
    let data_start = if bytes.get(header_end..header_end + 7) == Some(b"ENDHDR\n") {
        header_end + 7
    } else if bytes.get(header_end..header_end + 6) == Some(b"ENDHDR") {
        header_end + 6
    } else {
        return None;
    };
    let bytes_per = if maxval > 255 { 2 } else { 1 };
    let data = &bytes[data_start..];
    if data.len() < width * height * depth * bytes_per {
        return None;
    }
    let sample = |index: usize| -> u32 {
        if bytes_per == 1 {
            data[index] as u32
        } else {
            ((data[index * 2] as u32) << 8) | data[index * 2 + 1] as u32
        }
    };
    let scale = |value: u32| -> u8 {
        ((value.min(maxval as u32) as u64 * 255 + (maxval as u64 / 2)) / maxval as u64) as u8
    };
    let mut pixels = Vec::with_capacity(width * height);
    for i in 0..width * height {
        let base = i * depth;
        let color = match depth {
            1 => {
                let v = scale(sample(base));
                Rgba { r: v, g: v, b: v, a: 255 }
            }
            2 => {
                let v = scale(sample(base));
                Rgba { r: v, g: v, b: v, a: scale(sample(base + 1)) }
            }
            3 => Rgba {
                r: scale(sample(base)),
                g: scale(sample(base + 1)),
                b: scale(sample(base + 2)),
                a: 255,
            },
            _ => Rgba {
                r: scale(sample(base)),
                g: scale(sample(base + 1)),
                b: scale(sample(base + 2)),
                a: scale(sample(base + 3)),
            },
        };
        pixels.push(color);
    }
    Some(DecodedImage { width, height, pixels })
}

// ---- minimal PNG decoder with zlib/DEFLATE inflate ------------------------

struct BitReader<'a> {
    data: &'a [u8],
    byte_pos: usize,
    bit_pos: u32,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            byte_pos: 0,
            bit_pos: 0,
        }
    }

    fn read_bit(&mut self) -> Option<u32> {
        if self.byte_pos >= self.data.len() {
            return None;
        }
        let bit = (self.data[self.byte_pos] >> self.bit_pos) & 1;
        self.bit_pos += 1;
        if self.bit_pos == 8 {
            self.bit_pos = 0;
            self.byte_pos += 1;
        }
        Some(bit as u32)
    }

    fn read_bits(&mut self, count: u32) -> Option<u32> {
        let mut value = 0u32;
        for i in 0..count {
            value |= self.read_bit()? << i;
        }
        Some(value)
    }

    fn align(&mut self) {
        if self.bit_pos != 0 {
            self.bit_pos = 0;
            self.byte_pos += 1;
        }
    }

    fn read_bytes(&mut self, count: usize) -> Option<Vec<u8>> {
        self.align();
        if self.byte_pos + count > self.data.len() {
            return None;
        }
        let out = self.data[self.byte_pos..self.byte_pos + count].to_vec();
        self.byte_pos += count;
        Some(out)
    }
}

struct Huffman {
    counts: [u16; 16],
    symbols: Vec<u16>,
}

impl Huffman {
    fn from_lengths(lengths: &[u8]) -> Option<Self> {
        let mut counts = [0u16; 16];
        for &len in lengths {
            if len as usize >= counts.len() {
                return None;
            }
            if len > 0 {
                counts[len as usize] += 1;
            }
        }
        let mut offsets = [0u16; 16];
        let mut sum = 0u16;
        for bits in 1..16 {
            offsets[bits] = sum;
            sum += counts[bits];
        }
        let mut symbols = vec![0u16; sum as usize];
        for (symbol, &len) in lengths.iter().enumerate() {
            if len > 0 {
                let index = offsets[len as usize] as usize;
                symbols[index] = symbol as u16;
                offsets[len as usize] += 1;
            }
        }
        Some(Huffman { counts, symbols })
    }

    fn decode(&self, reader: &mut BitReader) -> Option<u16> {
        let mut code = 0u32;
        let mut first = 0u32;
        let mut index = 0u32;
        for len in 1..=15 {
            code |= reader.read_bit()?;
            let count = self.counts[len] as u32;
            if code >= first && code - first < count {
                return self.symbols.get((index + code - first) as usize).copied();
            }
            index += count;
            first += count;
            first <<= 1;
            code <<= 1;
        }
        None
    }
}

fn inflate_zlib(data: &[u8]) -> Option<Vec<u8>> {
    if data.len() < 2 {
        return None;
    }
    let cmf = data[0];
    let flg = data[1];
    if (cmf & 0x0f) != 8 {
        return None;
    }
    if ((cmf as u16) * 256 + flg as u16) % 31 != 0 {
        return None;
    }
    let start = if (flg & 0x20) != 0 { 6 } else { 2 };
    inflate_deflate(&data[start..])
}

fn inflate_deflate(data: &[u8]) -> Option<Vec<u8>> {
    let mut reader = BitReader::new(data);
    let mut out = Vec::new();
    loop {
        let final_block = reader.read_bit()? != 0;
        let block_type = reader.read_bits(2)?;
        match block_type {
            0 => {
                let len_bytes = reader.read_bytes(4)?;
                let len = u16::from_le_bytes([len_bytes[0], len_bytes[1]]) as usize;
                let _nlen = u16::from_le_bytes([len_bytes[2], len_bytes[3]]);
                let bytes = reader.read_bytes(len)?;
                out.extend_from_slice(&bytes);
            }
            1 | 2 => {
                let (lit_table, dist_table) = if block_type == 1 {
                    let mut lit_lengths = vec![0u8; 288];
                    for (i, len) in lit_lengths.iter_mut().enumerate() {
                        *len = if i < 144 {
                            8
                        } else if i < 256 {
                            9
                        } else if i < 280 {
                            7
                        } else {
                            8
                        };
                    }
                    let dist_lengths = vec![5u8; 32];
                    (
                        Huffman::from_lengths(&lit_lengths)?,
                        Huffman::from_lengths(&dist_lengths)?,
                    )
                } else {
                    let hlit = reader.read_bits(5)? as usize + 257;
                    let hdist = reader.read_bits(5)? as usize + 1;
                    let hclen = reader.read_bits(4)? as usize + 4;
                    let order = [16u8, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15];
                    let mut code_lengths = vec![0u8; 19];
                    for i in 0..hclen {
                        code_lengths[order[i] as usize] = reader.read_bits(3)? as u8;
                    }
                    let code_table = Huffman::from_lengths(&code_lengths)?;
                    let total = hlit + hdist;
                    let mut lengths = Vec::with_capacity(total);
                    while lengths.len() < total {
                        let symbol = code_table.decode(&mut reader)?;
                        match symbol {
                            0..=15 => lengths.push(symbol as u8),
                            16 => {
                                let count = reader.read_bits(2)? as usize + 3;
                                let previous = *lengths.last()?;
                                for _ in 0..count {
                                    lengths.push(previous);
                                }
                            }
                            17 => {
                                let count = reader.read_bits(3)? as usize + 3;
                                lengths.extend(std::iter::repeat(0).take(count));
                            }
                            18 => {
                                let count = reader.read_bits(7)? as usize + 11;
                                lengths.extend(std::iter::repeat(0).take(count));
                            }
                            _ => return None,
                        }
                    }
                    let lit_lengths = lengths[..hlit].to_vec();
                    let dist_lengths = lengths[hlit..].to_vec();
                    (
                        Huffman::from_lengths(&lit_lengths)?,
                        Huffman::from_lengths(&dist_lengths)?,
                    )
                };
                let length_base: [usize; 29] = [
                    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51,
                    59, 67, 83, 99, 115, 131, 163, 195, 227, 258,
                ];
                let length_extra: [u32; 29] = [
                    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4,
                    4, 5, 5, 5, 5, 0,
                ];
                let dist_base: [usize; 30] = [
                    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385,
                    513, 769, 1025, 1537, 2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
                ];
                let dist_extra: [u32; 30] = [
                    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10,
                    10, 11, 11, 12, 12, 13, 13,
                ];
                loop {
                    let symbol = lit_table.decode(&mut reader)?;
                    if symbol < 256 {
                        out.push(symbol as u8);
                    } else if symbol == 256 {
                        break;
                    } else {
                        let length_index = (symbol - 257) as usize;
                        if length_index >= length_base.len() {
                            return None;
                        }
                        let extra = reader.read_bits(length_extra[length_index])? as usize;
                        let length = length_base[length_index] + extra;
                        let dist_symbol = dist_table.decode(&mut reader)? as usize;
                        if dist_symbol >= dist_base.len() {
                            return None;
                        }
                        let dist_extra_bits = reader.read_bits(dist_extra[dist_symbol])? as usize;
                        let distance = dist_base[dist_symbol] + dist_extra_bits;
                        if distance == 0 || distance > out.len() {
                            return None;
                        }
                        for _ in 0..length {
                            let byte = out[out.len() - distance];
                            out.push(byte);
                        }
                    }
                }
            }
            _ => return None,
        }
        if final_block {
            break;
        }
    }
    Some(out)
}

fn be_u32(bytes: &[u8]) -> u32 {
    u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])
}

fn paeth(a: u8, b: u8, c: u8) -> u8 {
    let a = a as i32;
    let b = b as i32;
    let c = c as i32;
    let p = a + b - c;
    let pa = (p - a).abs();
    let pb = (p - b).abs();
    let pc = (p - c).abs();
    if pa <= pb && pa <= pc {
        a as u8
    } else if pb <= pc {
        b as u8
    } else {
        c as u8
    }
}

fn decode_png(bytes: &[u8]) -> Option<DecodedImage> {
    let mut pos = 8usize;
    let mut width = 0usize;
    let mut height = 0usize;
    let mut bit_depth = 0u8;
    let mut color_type = 0u8;
    let mut interlaced = 0u8;
    let mut palette: Vec<Rgba> = Vec::new();
    let mut trns: Vec<u8> = Vec::new();
    let mut idat = Vec::new();
    while pos + 8 <= bytes.len() {
        let len = be_u32(&bytes[pos..pos + 4]) as usize;
        let kind = &bytes[pos + 4..pos + 8];
        let data_start = pos + 8;
        let data_end = data_start.checked_add(len)?;
        if data_end + 4 > bytes.len() {
            return None;
        }
        let data = &bytes[data_start..data_end];
        match kind {
            b"IHDR" => {
                if data.len() < 13 {
                    return None;
                }
                width = be_u32(&data[0..4]) as usize;
                height = be_u32(&data[4..8]) as usize;
                bit_depth = data[8];
                color_type = data[9];
                // compression and filter must be 0
                if data[10] != 0 || data[11] != 0 {
                    return None;
                }
                interlaced = data[12];
            }
            b"PLTE" => {
                palette.clear();
                for chunk in data.chunks_exact(3) {
                    palette.push(Rgba {
                        r: chunk[0],
                        g: chunk[1],
                        b: chunk[2],
                        a: 255,
                    });
                }
            }
            b"tRNS" => {
                trns = data.to_vec();
            }
            b"IDAT" => idat.extend_from_slice(data),
            b"IEND" => break,
            _ => {}
        }
        pos = data_end + 4;
    }
    if width == 0 || height == 0 || interlaced != 0 || bit_depth != 8 {
        return None;
    }
    let channels = match color_type {
        0 => 1usize,
        2 => 3,
        3 => 1,
        4 => 2,
        6 => 4,
        _ => return None,
    };
    let raw = inflate_zlib(&idat)?;
    let stride = width.checked_mul(channels)?;
    let expected = height.checked_mul(stride + 1)?;
    if raw.len() < expected {
        return None;
    }
    let mut rows = vec![0u8; width * height * channels];
    let bpp = channels;
    for y in 0..height {
        let filter = raw[y * (stride + 1)];
        let src = &raw[y * (stride + 1) + 1..y * (stride + 1) + 1 + stride];
        let row_start = y * stride;
        for x in 0..stride {
            let left = if x >= bpp {
                rows[row_start + x - bpp]
            } else {
                0
            };
            let up = if y > 0 {
                rows[row_start - stride + x]
            } else {
                0
            };
            let up_left = if y > 0 && x >= bpp {
                rows[row_start - stride + x - bpp]
            } else {
                0
            };
            let value = match filter {
                0 => src[x],
                1 => src[x].wrapping_add(left),
                2 => src[x].wrapping_add(up),
                3 => src[x].wrapping_add(((left as u16 + up as u16) / 2) as u8),
                4 => src[x].wrapping_add(paeth(left, up, up_left)),
                _ => return None,
            };
            rows[row_start + x] = value;
        }
    }
    let mut pixels = Vec::with_capacity(width * height);
    for i in 0..width * height {
        let base = i * channels;
        let color = match color_type {
            0 => {
                let v = rows[base];
                Rgba { r: v, g: v, b: v, a: 255 }
            }
            2 => Rgba {
                r: rows[base],
                g: rows[base + 1],
                b: rows[base + 2],
                a: 255,
            },
            3 => {
                let index = rows[base] as usize;
                let mut color = *palette.get(index)?;
                if let Some(&alpha) = trns.get(index) {
                    color.a = alpha;
                }
                color
            }
            4 => {
                let v = rows[base];
                Rgba { r: v, g: v, b: v, a: rows[base + 1] }
            }
            6 => Rgba {
                r: rows[base],
                g: rows[base + 1],
                b: rows[base + 2],
                a: rows[base + 3],
            },
            _ => return None,
        };
        pixels.push(color);
    }
    Some(DecodedImage { width, height, pixels })
}

// ---------------------------------------------------------------------------
// Flush/settle and small utilities
// ---------------------------------------------------------------------------

fn set_property_changed(
    engine: &mut Engine,
    object: ObjectId,
    name: &str,
    value: QmlValue,
) -> bool {
    if let Ok(existing) = engine.get_property(object, name) {
        if existing == value {
            return false;
        }
    }
    engine.set_property(object, name, value).is_ok()
}

fn run_flush(engine: &mut Engine, shared: &SharedState, reg: &AdvReg) {
    if reg.borrow().in_flush {
        return;
    }
    reg.borrow_mut().in_flush = true;
    for _pass in 0..4 {
        let mut changed = false;
        let mut retry = false;
        process_persistent_properties(engine, shared, reg, &mut changed);
        process_quantizers(engine, shared, reg, &mut changed, &mut retry);
        process_watchers(engine, reg, &mut changed);
        process_bounds(engine, reg, &mut changed, &mut retry);
        if !changed && !retry {
            break;
        }
        // A retry without an engine flush cannot pick up loader work here;
        // stop and let the next explicit flush settle it.
        if retry && !changed {
            break;
        }
    }
    reg.borrow_mut().in_flush = false;
}
