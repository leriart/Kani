// SPDX-License-Identifier: AGPL-3.0-only
//! Platform service and Wayland surface models: Hyprland/I3 state, global
//! shortcuts, focus grabs, screencopy views, idle inhibitors/monitors,
//! shortcut inhibitors, toplevels and `Quickshell.WindowManager`.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use qml_runtime::{Engine, ObjectId, QmlValue};
use qml_syntax::PropertyKind;

use crate::state::SharedState;
use crate::types::{add_prop, mutate_type};

type PlatformReg = Rc<RefCell<PlatformState>>;

#[derive(Default)]
struct PlatformState {
    shorts_pressed: HashMap<ObjectId, bool>,
    grabs: HashMap<ObjectId, GrabState>,
    idle_monitors: HashMap<ObjectId, IdleMonitorState>,
    inhibitors: HashMap<ObjectId, InhibitorState>,
    shortcut_inhibitors: HashMap<ObjectId, InhibitorState>,
    projector: HashMap<ObjectId, HashMap<String, ObjectId>>,
    projection_screens: HashMap<ObjectId, Vec<QmlValue>>,
    projection_windowsets: HashMap<ObjectId, Vec<QmlValue>>,
}

#[derive(Default)]
struct GrabState {
    active: bool,
    windows: Vec<ObjectId>,
}

#[derive(Default)]
struct IdleMonitorState {
    last_activity_ms: f64,
}

#[derive(Default)]
struct InhibitorState {}

pub(crate) fn install_platform_types(engine: &mut Engine) {
    // --- Hyprland --------------------------------------------------------
    mutate_type(engine, "Hyprland", |meta| {
        for (name, kind, default) in [
            ("activeToplevel", PropertyKind::Var, QmlValue::Null),
            ("eventSocketPath", PropertyKind::String, QmlValue::String(String::new())),
            ("requestSocketPath", PropertyKind::String, QmlValue::String(String::new())),
            ("usingLua", PropertyKind::Bool, QmlValue::Bool(false)),
        ] {
            add_prop(meta, name, kind, default, true);
        }
        for s in [
            "activeToplevelChanged", "focusedMonitorChanged", "focusedWorkspaceChanged",
            "rawEvent", "usingLuaChanged",
        ] {
            ensure_signal(meta, s);
        }
        for m in [
            "monitorFor", "refreshMonitors", "refreshToplevels", "refreshWorkspaces",
        ] {
            ensure_method(meta, m);
        }
    });
    mutate_type(engine, "HyprlandEvent", |meta| {
        add_prop(meta, "name", PropertyKind::String, QmlValue::String(String::new()), true);
        add_prop(meta, "data", PropertyKind::String, QmlValue::String(String::new()), true);
        ensure_method(meta, "parse");
    });
    mutate_type(engine, "HyprlandMonitor", |meta| {
        for (name, kind, default) in [
            ("id", PropertyKind::Int, QmlValue::Number(0.0)),
            ("name", PropertyKind::String, QmlValue::String(String::new())),
            ("description", PropertyKind::String, QmlValue::String(String::new())),
            ("focused", PropertyKind::Bool, QmlValue::Bool(false)),
            ("activeWorkspace", PropertyKind::Var, QmlValue::Null),
            ("lastIpcObject", PropertyKind::Var, QmlValue::Map(BTreeMap::new())),
            ("x", PropertyKind::Int, QmlValue::Number(0.0)),
            ("y", PropertyKind::Int, QmlValue::Number(0.0)),
            ("width", PropertyKind::Int, QmlValue::Number(0.0)),
            ("height", PropertyKind::Int, QmlValue::Number(0.0)),
            ("scale", PropertyKind::Real, QmlValue::Number(1.0)),
        ] {
            add_prop(meta, name, kind, default, true);
        }
        for s in [
            "activeWorkspaceChanged", "descriptionChanged", "focusedChanged",
            "heightChanged", "idChanged", "lastIpcObjectChanged", "nameChanged",
            "scaleChanged", "widthChanged", "xChanged", "yChanged",
        ] {
            ensure_signal(meta, s);
        }
        ensure_method(meta, "onActiveWorkspaceDestroyed");
    });
    mutate_type(engine, "HyprlandWorkspace", |meta| {
        for (name, kind, default) in [
            ("id", PropertyKind::Int, QmlValue::Number(0.0)),
            ("name", PropertyKind::String, QmlValue::String(String::new())),
            ("focused", PropertyKind::Bool, QmlValue::Bool(false)),
            ("active", PropertyKind::Bool, QmlValue::Bool(false)),
            ("urgent", PropertyKind::Bool, QmlValue::Bool(false)),
            ("hasFullscreen", PropertyKind::Bool, QmlValue::Bool(false)),
            ("monitor", PropertyKind::Var, QmlValue::Null),
            ("toplevels", PropertyKind::Var, empty_model()),
            ("lastIpcObject", PropertyKind::Var, QmlValue::Map(BTreeMap::new())),
        ] {
            add_prop(meta, name, kind, default, true);
        }
        for s in [
            "activeChanged", "focusedChanged", "hasFullscreenChanged", "idChanged",
            "lastIpcObjectChanged", "monitorChanged", "nameChanged", "urgentChanged",
        ] {
            ensure_signal(meta, s);
        }
        for m in ["activate", "onMonitorDestroyed", "updateUrgent"] {
            ensure_method(meta, m);
        }
    });
    mutate_type(engine, "HyprlandToplevel", |meta| {
        for (name, kind, default) in [
            ("address", PropertyKind::String, QmlValue::String(String::new())),
            ("title", PropertyKind::String, QmlValue::String(String::new())),
            ("appClass", PropertyKind::String, QmlValue::String(String::new())),
            ("workspace", PropertyKind::Var, QmlValue::Null),
            ("monitor", PropertyKind::Var, QmlValue::Null),
            ("focused", PropertyKind::Bool, QmlValue::Bool(false)),
            ("activated", PropertyKind::Bool, QmlValue::Bool(false)),
            ("handle", PropertyKind::Var, QmlValue::Null),
            ("wayland", PropertyKind::Var, QmlValue::Null),
            ("urgent", PropertyKind::Bool, QmlValue::Bool(false)),
            ("lastIpcObject", PropertyKind::Var, QmlValue::Map(BTreeMap::new())),
        ] {
            add_prop(meta, name, kind, default, true);
        }
        for s in [
            "activatedChanged", "addressChanged", "hyprlandHandleChanged",
            "lastIpcObjectChanged", "monitorChanged", "titleChanged", "urgentChanged",
            "waylandHandleChanged", "workspaceChanged",
        ] {
            ensure_signal(meta, s);
        }
        ensure_method(meta, "onActivatedChanged");
    });

    // --- I3 --------------------------------------------------------------
    mutate_type(engine, "I3", |meta| {
        for (name, kind, default) in [
            ("focusedMonitor", PropertyKind::Var, QmlValue::Null),
            ("focusedWorkspace", PropertyKind::Var, QmlValue::Null),
            ("monitors", PropertyKind::Var, empty_model()),
            ("workspaces", PropertyKind::Var, empty_model()),
            ("socketPath", PropertyKind::String, QmlValue::String(String::new())),
        ] {
            add_prop(meta, name, kind, default, true);
        }
        for s in ["connected", "focusedMonitorChanged", "focusedWorkspaceChanged", "rawEvent"] {
            ensure_signal(meta, s);
        }
        for m in [
            "dispatch", "findMonitorByName", "monitorFor", "refreshMonitors",
            "refreshWorkspaces",
        ] {
            ensure_method(meta, m);
        }
    });
    mutate_type(engine, "I3Event", |meta| {
        add_prop(meta, "data", PropertyKind::Var, QmlValue::Null, true);
        add_prop(meta, "type", PropertyKind::String, QmlValue::String(String::new()), true);
    });
    mutate_type(engine, "I3IpcListener", |meta| {
        add_prop(meta, "subscriptions", PropertyKind::List, QmlValue::Array(Vec::new()), false);
        ensure_signal(meta, "ipcEvent");
        ensure_signal(meta, "subscriptionsChanged");
    });
    mutate_type(engine, "I3Monitor", |meta| {
        for (name, kind, default) in [
            ("id", PropertyKind::Int, QmlValue::Number(0.0)),
            ("name", PropertyKind::String, QmlValue::String(String::new())),
            ("focused", PropertyKind::Bool, QmlValue::Bool(false)),
            ("activeWorkspace", PropertyKind::Var, QmlValue::Null),
            ("focusedWorkspace", PropertyKind::Var, QmlValue::Null),
            ("power", PropertyKind::Bool, QmlValue::Bool(false)),
            ("x", PropertyKind::Int, QmlValue::Number(0.0)),
            ("y", PropertyKind::Int, QmlValue::Number(0.0)),
            ("width", PropertyKind::Int, QmlValue::Number(0.0)),
            ("height", PropertyKind::Int, QmlValue::Number(0.0)),
            ("scale", PropertyKind::Real, QmlValue::Number(1.0)),
            ("lastIpcObject", PropertyKind::Var, QmlValue::Map(BTreeMap::new())),
        ] {
            add_prop(meta, name, kind, default, true);
        }
        for s in [
            "activeWorkspaceChanged", "focusedChanged", "heightChanged", "idChanged",
            "lastIpcObjectChanged", "nameChanged", "powerChanged", "scaleChanged",
            "widthChanged", "xChanged", "yChanged",
        ] {
            ensure_signal(meta, s);
        }
        ensure_method(meta, "onActiveWorkspaceDestroyed");
    });
    mutate_type(engine, "I3Workspace", |meta| {
        for (name, kind, default) in [
            ("id", PropertyKind::Int, QmlValue::Number(0.0)),
            ("name", PropertyKind::String, QmlValue::String(String::new())),
            ("num", PropertyKind::Int, QmlValue::Number(0.0)),
            ("number", PropertyKind::Int, QmlValue::Number(0.0)),
            ("focused", PropertyKind::Bool, QmlValue::Bool(false)),
            ("active", PropertyKind::Bool, QmlValue::Bool(false)),
            ("urgent", PropertyKind::Bool, QmlValue::Bool(false)),
            ("monitor", PropertyKind::Var, QmlValue::Null),
            ("lastIpcObject", PropertyKind::Var, QmlValue::Map(BTreeMap::new())),
        ] {
            add_prop(meta, name, kind, default, true);
        }
        for s in [
            "activeChanged", "focusedChanged", "idChanged", "lastIpcObjectChanged",
            "monitorChanged", "nameChanged", "numberChanged", "urgentChanged",
        ] {
            ensure_signal(meta, s);
        }
        for m in ["activate", "onMonitorDestroyed"] {
            ensure_method(meta, m);
        }
    });

    // --- GlobalShortcut / HyprlandFocusGrab / HyprlandWindow --------------
    mutate_type(engine, "GlobalShortcut", |meta| {
        for (name, kind, default) in [
            ("appid", PropertyKind::String, QmlValue::String(String::new())),
            ("name", PropertyKind::String, QmlValue::String(String::new())),
            ("description", PropertyKind::String, QmlValue::String(String::new())),
            ("triggerDescription", PropertyKind::String, QmlValue::String(String::new())),
            ("pressed", PropertyKind::Bool, QmlValue::Bool(false)),
        ] {
            add_prop(meta, name, kind, default, name == "pressed");
        }
        for s in [
            "appidChanged", "descriptionChanged", "nameChanged", "pressed",
            "pressedChanged", "released", "triggerDescriptionChanged",
        ] {
            ensure_signal(meta, s);
        }
        for m in ["onPressed", "onReleased", "press", "release"] {
            ensure_method(meta, m);
        }
    });
    mutate_type(engine, "HyprlandFocusGrab", |meta| {
        add_prop(meta, "active", PropertyKind::Bool, QmlValue::Bool(false), false);
        add_prop(meta, "windows", PropertyKind::List, QmlValue::Array(Vec::new()), false);
        for s in ["activeChanged", "cleared", "windowsChanged"] {
            ensure_signal(meta, s);
        }
        for m in ["onGrabActivated", "onGrabCleared", "onProxyConnected", "clear"] {
            ensure_method(meta, m);
        }
    });
    mutate_type(engine, "HyprlandWindow", |meta| {
        add_prop(meta, "opacity", PropertyKind::Real, QmlValue::Number(1.0), false);
        add_prop(meta, "visibleMask", PropertyKind::Var, QmlValue::Null, false);
        ensure_signal(meta, "opacityChanged");
        ensure_signal(meta, "visibleMaskChanged");
        for m in [
            "onProxyWindowDestroyed", "onVisibleMaskDestroyed", "onWaylandSurfaceCreated",
            "onWaylandSurfaceDestroyed", "onWaylandWindowDestroyed", "onWindowConnected",
            "onWindowPolished", "onWindowVisibleChanged", "updateVisibleMask",
        ] {
            ensure_method(meta, m);
        }
    });

    // --- ScreencopyView ---------------------------------------------------
    mutate_type(engine, "ScreencopyView", |meta| {
        for (name, kind, default) in [
            ("captureSource", PropertyKind::Var, QmlValue::Null),
            ("constraintSize", PropertyKind::Var, size_map(0.0, 0.0)),
            ("hasContent", PropertyKind::Bool, QmlValue::Bool(false)),
            ("live", PropertyKind::Bool, QmlValue::Bool(false)),
            ("paintCursor", PropertyKind::Bool, QmlValue::Bool(false)),
            ("sourceSize", PropertyKind::Var, size_map(0.0, 0.0)),
            ("width", PropertyKind::Real, QmlValue::Number(0.0)),
            ("height", PropertyKind::Real, QmlValue::Number(0.0)),
            ("implicitWidth", PropertyKind::Real, QmlValue::Number(0.0)),
            ("implicitHeight", PropertyKind::Real, QmlValue::Number(0.0)),
            ("visible", PropertyKind::Bool, QmlValue::Bool(true)),
            ("data", PropertyKind::List, QmlValue::Array(Vec::new())),
        ] {
            add_prop(meta, name, kind, default, name == "hasContent" || name == "sourceSize");
        }
        for s in [
            "captureSourceChanged", "constraintSizeChanged", "hasContentChanged",
            "liveChanged", "paintCursorsChanged", "sourceSizeChanged", "stopped",
        ] {
            ensure_signal(meta, s);
        }
        for m in [
            "captureFrame", "destroyContextWithUpdate", "onBuffersReady",
            "onCaptureSourceDestroyed", "onFrameCaptured",
        ] {
            ensure_method(meta, m);
        }
    });

    // --- Idle inhibitor / monitor / shortcut inhibitor -------------------
    mutate_type(engine, "IdleInhibitor", |meta| {
        add_prop(meta, "enabled", PropertyKind::Bool, QmlValue::Bool(false), false);
        add_prop(meta, "window", PropertyKind::Var, QmlValue::Null, false);
        add_prop(meta, "inhibiting", PropertyKind::Bool, QmlValue::Bool(false), true);
        ensure_signal(meta, "enabledChanged");
        ensure_signal(meta, "windowChanged");
        for m in [
            "onWaylandSurfaceCreated", "onWaylandSurfaceDestroyed",
            "onWaylandWindowDestroyed", "onWindowDestroyed", "onWindowVisibilityChanged",
        ] {
            ensure_method(meta, m);
        }
    });
    mutate_type(engine, "IdleMonitor", |meta| {
        add_prop(meta, "enabled", PropertyKind::Bool, QmlValue::Bool(true), false);
        add_prop(meta, "isIdle", PropertyKind::Bool, QmlValue::Bool(false), true);
        add_prop(meta, "respectInhibitors", PropertyKind::Bool, QmlValue::Bool(true), false);
        add_prop(meta, "timeout", PropertyKind::Real, QmlValue::Number(0.0), false);
        for s in ["enabledChanged", "isIdleChanged", "respectInhibitorsChanged", "timeoutChanged"] {
            ensure_signal(meta, s);
        }
        ensure_method(meta, "reset");
    });
    mutate_type(engine, "ShortcutInhibitor", |meta| {
        add_prop(meta, "enabled", PropertyKind::Bool, QmlValue::Bool(false), false);
        add_prop(meta, "window", PropertyKind::Var, QmlValue::Null, false);
        add_prop(meta, "active", PropertyKind::Bool, QmlValue::Bool(false), true);
        for s in ["enabledChanged", "windowChanged", "activeChanged", "cancelled"] {
            ensure_signal(meta, s);
        }
        for m in [
            "onWindowDestroyed", "onWindowVisibilityChanged", "onWaylandWindowDestroyed",
            "onWaylandSurfaceCreated", "onWaylandSurfaceDestroyed",
            "onInhibitorActiveChanged",
        ] {
            ensure_method(meta, m);
        }
    });

    // --- Toplevel / ToplevelManager --------------------------------------
    mutate_type(engine, "Toplevel", |meta| {
        for (name, kind, default) in [
            ("title", PropertyKind::String, QmlValue::String(String::new())),
            ("appId", PropertyKind::String, QmlValue::String(String::new())),
            ("activated", PropertyKind::Bool, QmlValue::Bool(false)),
            ("maximized", PropertyKind::Bool, QmlValue::Bool(false)),
            ("fullscreen", PropertyKind::Bool, QmlValue::Bool(false)),
            ("minimized", PropertyKind::Bool, QmlValue::Bool(false)),
            ("visible", PropertyKind::Bool, QmlValue::Bool(true)),
            ("width", PropertyKind::Int, QmlValue::Number(0.0)),
            ("height", PropertyKind::Int, QmlValue::Number(0.0)),
            ("parent", PropertyKind::Var, QmlValue::Null),
            ("screens", PropertyKind::List, QmlValue::Array(Vec::new())),
        ] {
            add_prop(meta, name, kind, default, false);
        }
        for s in [
            "activatedChanged", "appIdChanged", "closed", "fullscreenChanged",
            "maximizedChanged", "minimizedChanged", "parentChanged", "screensChanged",
            "titleChanged",
        ] {
            ensure_signal(meta, s);
        }
        for m in [
            "activate", "close", "onClosed", "onRectangleProxyConnected",
            "onRectangleProxyDestroyed", "setRectangle", "unsetRectangle",
        ] {
            ensure_method(meta, m);
        }
    });

    // --- WindowManager / Windowset / projection -------------------------
    mutate_type(engine, "WindowManager", |meta| {
        add_prop(meta, "windowsets", PropertyKind::List, QmlValue::Array(Vec::new()), true);
        add_prop(meta, "windowsetProjections", PropertyKind::List, QmlValue::Array(Vec::new()), true);
        ensure_method(meta, "screenProjection");
    });
    mutate_type(engine, "Windowset", |meta| {
        for (name, kind, default) in [
            ("id", PropertyKind::String, QmlValue::String(String::new())),
            ("name", PropertyKind::String, QmlValue::String(String::new())),
            ("coordinates", PropertyKind::List, QmlValue::Array(Vec::new())),
            ("active", PropertyKind::Bool, QmlValue::Bool(false)),
            ("projection", PropertyKind::Var, QmlValue::Null),
            ("shouldDisplay", PropertyKind::Bool, QmlValue::Bool(true)),
            ("urgent", PropertyKind::Bool, QmlValue::Bool(false)),
            ("canActivate", PropertyKind::Bool, QmlValue::Bool(true)),
            ("canDeactivate", PropertyKind::Bool, QmlValue::Bool(true)),
            ("canRemove", PropertyKind::Bool, QmlValue::Bool(true)),
            ("canSetProjection", PropertyKind::Bool, QmlValue::Bool(true)),
        ] {
            add_prop(meta, name, kind, default, false);
        }
        for s in [
            "activeChanged", "canActivateChanged", "canDeactivateChanged",
            "canRemoveChanged", "canSetProjectionChanged", "coordinatesChanged",
            "idChanged", "nameChanged", "projectionChanged", "shouldDisplayChanged",
            "urgentChanged",
        ] {
            ensure_signal(meta, s);
        }
        for m in ["activate", "deactivate", "remove", "setProjection"] {
            ensure_method(meta, m);
        }
    });
    mutate_type(engine, "WindowsetProjection", |meta| {
        add_prop(meta, "screens", PropertyKind::List, QmlValue::Array(Vec::new()), true);
        add_prop(meta, "windowsets", PropertyKind::List, QmlValue::Array(Vec::new()), true);
        ensure_signal(meta, "screensChanged");
        ensure_signal(meta, "windowsetsChanged");
    });
    mutate_type(engine, "ScreenProjection", |meta| {
        if meta.properties.is_empty() {
            add_prop(meta, "screens", PropertyKind::List, QmlValue::Array(Vec::new()), true);
            add_prop(meta, "windowsets", PropertyKind::List, QmlValue::Array(Vec::new()), true);
        }
        ensure_signal(meta, "screensChanged");
        ensure_signal(meta, "windowsetsChanged");
    });
}

pub(crate) fn register_platform_hooks(engine: &mut Engine, shared: SharedState) {
    let reg: PlatformReg = Rc::new(RefCell::new(PlatformState::default()));
    register_hyprland_i3(engine, shared.clone(), reg.clone());
    register_shortcuts_and_grabs(engine, reg.clone());
    register_screencopy(engine, reg.clone());
    register_idle_and_shortcuts_inhibitors(engine, reg.clone());
    register_toplevel_and_wm(engine, reg.clone());

    {
        let reg = reg.clone();
        engine.register_native_flush_hook(move |engine| {
            run_platform_flush(engine, &reg);
        });
    }
    {
        let reg = reg.clone();
        engine.register_native_global_destroy_hook(move |_engine, object| {
            let mut state = reg.borrow_mut();
            state.shorts_pressed.remove(&object);
            state.grabs.remove(&object);
            state.idle_monitors.remove(&object);
            state.inhibitors.remove(&object);
            state.shortcut_inhibitors.remove(&object);
            state.projector.remove(&object);
            state.projection_screens.remove(&object);
            state.projection_windowsets.remove(&object);
            for windows in state.grabs.values_mut() {
                windows.windows.retain(|id| *id != object);
            }
        });
    }
}

fn register_hyprland_i3(engine: &mut Engine, shared: SharedState, _reg: PlatformReg) {
    let hyprland = engine
        .global_value("Hyprland")
        .and_then(|v| v.as_object())
        .unwrap_or_else(|| {
            let object = engine.create_object("Hyprland", None);
            engine.install_singleton("Hyprland", object);
            object
        });
    let mut socket_paths = (String::new(), String::new());
    if let Some(signature) = shared
        .borrow()
        .env("HYPRLAND_INSTANCE_SIGNATURE")
        .filter(|s| !s.is_empty())
    {
        let runtime = shared
            .borrow()
            .env("XDG_RUNTIME_DIR")
            .unwrap_or_else(|| "/tmp".into());
        let base = format!("{runtime}/hypr/{signature}");
        socket_paths = (
            format!("{base}/.socket2.sock"),
            format!("{base}/.socket.sock"),
        );
    }
    let _ = engine.set_property(hyprland, "eventSocketPath", QmlValue::String(socket_paths.0));
    let _ = engine.set_property(hyprland, "requestSocketPath", QmlValue::String(socket_paths.1));
    let _ = engine.set_property(hyprland, "usingLua", QmlValue::Bool(false));
    let _ = engine.set_property(hyprland, "activeToplevel", QmlValue::Null);

    // Ensure collection properties are model values.
    for prop in ["workspaces", "monitors", "clients", "toplevels"] {
        if engine
            .get_property(hyprland, prop)
            .ok()
            .is_none_or(|v| matches!(v, QmlValue::Undefined | QmlValue::Null))
        {
            let _ = engine.set_property(hyprland, prop, empty_model());
        }
    }
    engine.register_native_method(hyprland, "monitorFor", |engine, _object, args| {
        let target = args.first();
        let monitors = engine
            .global_value("Hyprland")
            .and_then(|v| v.as_object())
            .and_then(|id| engine.get_property(id, "monitors").ok())
            .unwrap_or(QmlValue::Null);
        let values = model_values(&monitors);
        for value in values {
            if let Some(id) = value.as_object() {
                if let Some(target) = target {
                    let matches = match target {
                        QmlValue::Object(obj) => *obj == id,
                        QmlValue::Number(n) => {
                            engine.get_property(id, "id").ok().and_then(|v| v.as_f64()) == Some(*n)
                        }
                        QmlValue::String(text) => engine
                            .get_property(id, "name")
                            .ok()
                            .map(|v| v.to_js_string() == *text)
                            .unwrap_or(false),
                        _ => false,
                    };
                    if matches {
                        return Ok(QmlValue::Object(id));
                    }
                }
            }
        }
        Ok(QmlValue::Null)
    });
    for method in ["refreshMonitors", "refreshToplevels", "refreshWorkspaces"] {
        engine.register_native_method(hyprland, method, |engine, object, _args| {
            let _ = engine.emit_signal(object, "rawEvent", Vec::new());
            let _ = engine.emit_signal(object, "focusedMonitorChanged", Vec::new());
            let _ = engine.emit_signal(object, "focusedWorkspaceChanged", Vec::new());
            Ok(QmlValue::Undefined)
        });
    }
    engine.register_native_method(hyprland, "dispatch", |_engine, _object, args| {
        Ok(QmlValue::Bool(!args.is_empty()))
    });

    // Hyprland model objects.
    for type_name in ["HyprlandMonitor", "HyprlandWorkspace", "HyprlandToplevel", "HyprlandEvent"] {
        engine.register_native_factory(type_name, |engine, object| {
            engine.register_native_method(object, "onActiveWorkspaceDestroyed", |_e, _o, _a| Ok(QmlValue::Undefined));
            engine.register_native_method(object, "onMonitorDestroyed", |_e, _o, _a| Ok(QmlValue::Undefined));
            engine.register_native_method(object, "onActivatedChanged", |engine, object, _args| {
                let activated = engine
                    .get_property(object, "activated")
                    .ok()
                    .map(|v| v.is_truthy())
                    .unwrap_or(false);
                let _ = engine.emit_signal(object, "activatedChanged", Vec::new());
                let _ = activated;
                Ok(QmlValue::Undefined)
            });
            engine.register_native_method(object, "activate", |engine, object, _args| {
                let _ = set_if_changed(engine, object, "active", QmlValue::Bool(true));
                let _ = set_if_changed(engine, object, "focused", QmlValue::Bool(true));
                let _ = set_if_changed(engine, object, "activated", QmlValue::Bool(true));
                Ok(QmlValue::Undefined)
            });
            engine.register_native_method(object, "updateUrgent", |engine, object, _args| {
                let urgent = engine
                    .get_property(object, "urgent")
                    .ok()
                    .map(|v| v.is_truthy())
                    .unwrap_or(false);
                let _ = set_if_changed(engine, object, "urgent", QmlValue::Bool(urgent));
                Ok(QmlValue::Undefined)
            });
            engine.register_native_method(object, "parse", |engine, object, args| {
                let raw = args.first().map(QmlValue::to_js_string).unwrap_or_default();
                let (name, data) = if let Some((name, data)) = raw.split_once(">>") {
                    (name.to_string(), data.to_string())
                } else if let Some((name, data)) = raw.split_once(' ') {
                    (name.to_string(), data.to_string())
                } else {
                    (raw.clone(), String::new())
                };
                let _ = set_if_changed(engine, object, "name", QmlValue::String(name));
                let _ = set_if_changed(engine, object, "data", QmlValue::String(data));
                Ok(QmlValue::Object(object))
            });
        });
    }

    // I3 singleton.
    let i3 = engine
        .global_value("I3")
        .and_then(|v| v.as_object())
        .unwrap_or_else(|| {
            let object = engine.create_object("I3", None);
            engine.install_singleton("I3", object);
            object
        });
    let socket = shared
        .borrow()
        .env("I3SOCK")
        .or_else(|| shared.borrow().env("SWAYSOCK"))
        .unwrap_or_default();
    let _ = engine.set_property(i3, "socketPath", QmlValue::String(socket));
    let _ = engine.set_property(i3, "monitors", empty_model());
    let _ = engine.set_property(i3, "workspaces", empty_model());
    engine.register_native_method(i3, "dispatch", |_e, _o, args| {
        Ok(QmlValue::Bool(!args.is_empty()))
    });
    engine.register_native_method(i3, "findMonitorByName", |engine, _object, args| {
        let name = args.first().map(QmlValue::to_js_string).unwrap_or_default();
        let monitors = engine
            .global_value("I3")
            .and_then(|v| v.as_object())
            .and_then(|id| engine.get_property(id, "monitors").ok())
            .unwrap_or(QmlValue::Null);
        for value in model_values(&monitors) {
            if let Some(id) = value.as_object() {
                if engine
                    .get_property(id, "name")
                    .ok()
                    .map(|v| v.to_js_string() == name)
                    .unwrap_or(false)
                {
                    return Ok(QmlValue::Object(id));
                }
            }
        }
        Ok(QmlValue::Null)
    });
    engine.register_native_method(i3, "monitorFor", |engine, _object, args| {
        let target = args.first();
        let monitors = engine
            .global_value("I3")
            .and_then(|v| v.as_object())
            .and_then(|id| engine.get_property(id, "monitors").ok())
            .unwrap_or(QmlValue::Null);
        for value in model_values(&monitors) {
            if let Some(id) = value.as_object() {
                let matches = match target {
                    Some(QmlValue::Object(obj)) => *obj == id,
                    Some(QmlValue::Number(n)) => {
                        engine.get_property(id, "id").ok().and_then(|v| v.as_f64()) == Some(*n)
                    }
                    Some(QmlValue::String(text)) => engine
                        .get_property(id, "name")
                        .ok()
                        .map(|v| v.to_js_string() == *text)
                        .unwrap_or(false),
                    _ => false,
                };
                if matches {
                    return Ok(QmlValue::Object(id));
                }
            }
        }
        Ok(QmlValue::Null)
    });
    for method in ["refreshMonitors", "refreshWorkspaces"] {
        engine.register_native_method(i3, method, |engine, object, _args| {
            let _ = engine.emit_signal(object, "rawEvent", Vec::new());
            Ok(QmlValue::Undefined)
        });
    }
    engine.register_native_factory("I3IpcListener", |engine, object| {
        let _ = engine;
        let _ = object;
    });
    engine.register_native_factory("I3Monitor", |engine, object| {
        engine.register_native_method(object, "onActiveWorkspaceDestroyed", |_e, _o, _a| Ok(QmlValue::Undefined));
    });
    engine.register_native_factory("I3Workspace", |engine, object| {
        engine.register_native_method(object, "onMonitorDestroyed", |_e, _o, _a| Ok(QmlValue::Undefined));
        engine.register_native_method(object, "activate", |engine, object, _args| {
            let _ = set_if_changed(engine, object, "active", QmlValue::Bool(true));
            let _ = set_if_changed(engine, object, "focused", QmlValue::Bool(true));
            Ok(QmlValue::Undefined)
        });
    });
}

fn register_shortcuts_and_grabs(engine: &mut Engine, reg: PlatformReg) {
    let shortcut_reg = reg.clone();
    let shortcut_reg_inner = reg.clone();
    engine.register_native_factory("GlobalShortcut", move |engine, object| {
        shortcut_reg.borrow_mut().shorts_pressed.insert(object, false);
        for (method, pressed) in [
            ("onPressed", true), ("press", true), ("onReleased", false), ("release", false),
        ] {
            let reg = shortcut_reg_inner.clone();
            engine.register_native_method(object, method, move |engine, object, _args| {
                let previous = {
                    let mut state = reg.borrow_mut();
                    let entry = state.shorts_pressed.entry(object).or_insert(false);
                    let prev = *entry;
                    *entry = pressed;
                    prev
                };
                if previous != pressed {
                    let _ = set_if_changed(
                        engine,
                        object,
                        "pressed",
                        QmlValue::Bool(pressed),
                    );
                    if pressed {
                        let _ = engine.emit_signal_now(object, "pressed", Vec::new());
                    } else {
                        let _ = engine.emit_signal_now(object, "released", Vec::new());
                    }
                }
                Ok(QmlValue::Undefined)
            });
        }
    });
    engine.register_native_factory("HyprlandFocusGrab", move |engine, object| {
        reg.borrow_mut().grabs.insert(object, GrabState::default());
        engine.register_native_method(object, "onGrabActivated", {
            let reg = reg.clone();
            move |engine, object, _args| {
                let was = {
                    let mut state = reg.borrow_mut();
                    let st = state.grabs.entry(object).or_default();
                    let was = st.active;
                    st.active = true;
                    was
                };
                let _ = set_if_changed(engine, object, "active", QmlValue::Bool(true));
                let _ = was;
                Ok(QmlValue::Undefined)
            }
        });
        engine.register_native_method(object, "onGrabCleared", {
            let reg = reg.clone();
            move |engine, object, _args| {
                let was = {
                    let mut state = reg.borrow_mut();
                    let st = state.grabs.entry(object).or_default();
                    let was = st.active;
                    st.active = false;
                    was
                };
                let _ = set_if_changed(engine, object, "active", QmlValue::Bool(false));
                let _ = was;
                let _ = engine.emit_signal_now(object, "cleared", Vec::new());
                Ok(QmlValue::Undefined)
            }
        }, );
        engine.register_native_method(object, "clear", {
            let reg = reg.clone();
            move |engine, object, _args| {
                let was = {
                    let mut state = reg.borrow_mut();
                    let st = state.grabs.entry(object).or_default();
                    let was = st.active;
                    st.active = false;
                    was
                };
                let _ = set_if_changed(engine, object, "active", QmlValue::Bool(false));
                let _ = was;
                let _ = engine.emit_signal_now(object, "cleared", Vec::new());
                Ok(QmlValue::Undefined)
            }
        });
        engine.register_native_method(object, "onProxyConnected", {
            let reg = reg.clone();
            move |engine, object, args| {
                let window = args.first().cloned().unwrap_or(QmlValue::Null);
                let mut list = engine
                    .get_property(object, "windows")
                    .ok()
                    .and_then(|v| v.as_array().map(|a| a.to_vec()))
                    .unwrap_or_default();
                if !window.is_nullish() {
                    list.push(window);
                }
                let _ = set_if_changed(engine, object, "windows", QmlValue::Array(list));
                reg.borrow_mut().grabs.entry(object).or_default();
                Ok(QmlValue::Undefined)
            }
        });
    });
}

fn register_screencopy(engine: &mut Engine, _reg: PlatformReg) {
    engine.register_native_factory("ScreencopyView", |engine, object| {
        let refresh = |engine: &mut Engine, object: ObjectId| {
            let source = engine
                .get_property(object, "captureSource")
                .ok()
                .filter(|v| !v.is_nullish());
            let src_size = source
                .as_ref()
                .and_then(|v| source_size(engine, v));
            let constraint = read_size(engine, object, "constraintSize");
            let (mut w, mut h) = src_size.unwrap_or((0.0, 0.0));
            if let Some((cw, ch)) = constraint {
                if cw > 0.0 && ch > 0.0 && w > 0.0 && h > 0.0 {
                    let scale = (cw / w).min(ch / h).min(1.0);
                    w = (w * scale).round();
                    h = (h * scale).round();
                } else if cw > 0.0 && w > 0.0 && h > 0.0 {
                    let scale = cw / w;
                    w = cw;
                    h = (h * scale).round();
                } else if ch > 0.0 && w > 0.0 && h > 0.0 {
                    let scale = ch / h;
                    h = ch;
                    w = (w * scale).round();
                }
            }
            let size = size_map(w, h);
            let _ = set_if_changed(engine, object, "sourceSize", size);
            let has_content = source.is_some() && w > 0.0 && h > 0.0;
            let changed = set_if_changed(
                engine,
                object,
                "hasContent",
                QmlValue::Bool(has_content),
            );
            if changed {
                let _ = engine.emit_signal(object, "hasContentChanged", Vec::new());
            }
            let _ = engine.emit_signal(object, "sourceSizeChanged", Vec::new());
        };
        for prop in ["captureSource", "constraintSize", "live"] {
            let refresh = refresh;
            engine.register_native_property_listener(object, prop, move |engine, object, _n, _v| {
                refresh(engine, object);
                if prop == "live" {
                    let _ = engine.emit_signal(object, "liveChanged", Vec::new());
                }
            });
        }
        engine.register_native_property_listener(object, "paintCursor", |engine, object, _n, _v| {
            let _ = engine.emit_signal(object, "paintCursorsChanged", Vec::new());
        });
        engine.register_native_method(object, "captureFrame", {
            let refresh = refresh;
            move |engine, object, _args| {
                let source = engine
                    .get_property(object, "captureSource")
                    .ok()
                    .filter(|v| !v.is_nullish());
                if source.is_none() {
                    return Ok(QmlValue::Undefined);
                }
                refresh(engine, object);
                let live = engine
                    .get_property(object, "live")
                    .ok()
                    .map(|v| v.is_truthy())
                    .unwrap_or(false);
                if !live {
                    let _ = engine.emit_signal(object, "stopped", Vec::new());
                }
                Ok(QmlValue::Undefined)
            }
        });
        engine.register_native_method(object, "destroyContextWithUpdate", |engine, object, _args| {
            let _ = set_if_changed(engine, object, "hasContent", QmlValue::Bool(false));
            let _ = set_if_changed(engine, object, "sourceSize", size_map(0.0, 0.0));
            let _ = engine.emit_signal(object, "hasContentChanged", Vec::new());
            let _ = engine.emit_signal(object, "sourceSizeChanged", Vec::new());
            let _ = engine.emit_signal(object, "stopped", Vec::new());
            Ok(QmlValue::Undefined)
        });
        for m in ["onBuffersReady", "onCaptureSourceDestroyed", "onFrameCaptured"] {
            engine.register_native_method(object, m, |_e, _o, _a| Ok(QmlValue::Undefined));
        }
        refresh(engine, object);
    });
}

fn register_idle_and_shortcuts_inhibitors(engine: &mut Engine, reg: PlatformReg) {
    let idle_reg = reg.clone();
    let inhibitor_reg = reg.clone();
    engine.register_native_factory("IdleInhibitor", move |engine, object| {
        idle_reg.borrow_mut().inhibitors.insert(object, InhibitorState::default());
        engine.register_native_method(object, "onWindowDestroyed", |engine, object, _args| {
            let _ = set_if_changed(engine, object, "window", QmlValue::Null);
            let _ = set_if_changed(engine, object, "inhibiting", QmlValue::Bool(false));
            Ok(QmlValue::Undefined)
        });
        for m in [
            "onWaylandSurfaceCreated", "onWaylandSurfaceDestroyed",
            "onWaylandWindowDestroyed", "onWindowVisibilityChanged",
        ] {
            engine.register_native_method(object, m, |engine, object, _args| {
                recompute_idle_inhibitor(engine, object);
                Ok(QmlValue::Undefined)
            });
        }
    });

    let monitor_reg = inhibitor_reg.clone();
    let monitor_inner = inhibitor_reg.clone();
    engine.register_native_factory("IdleMonitor", move |engine, object| {
        let wall = wall_ms();
        monitor_reg.borrow_mut().idle_monitors.insert(
            object,
            IdleMonitorState {
                last_activity_ms: engine.clock_ms(),
            },
        );
        let _ = engine.set_property(object, "__last_activity", QmlValue::Number(engine.clock_ms()));
        let _ = engine.set_property(object, "__last_activity_wall", QmlValue::Number(wall));
        engine.register_native_method(object, "reset", {
            let reg = monitor_inner.clone();
            move |engine, object, _args| {
                if let Some(st) = reg.borrow_mut().idle_monitors.get_mut(&object) {
                    st.last_activity_ms = engine.clock_ms();
                }
                let _ = engine.set_property(object, "__last_activity", QmlValue::Number(engine.clock_ms()));
                let _ = engine.set_property(object, "__last_activity_wall", QmlValue::Number(wall_ms()));
                let _ = set_if_changed(engine, object, "isIdle", QmlValue::Bool(false));
                Ok(QmlValue::Undefined)
            }
        });
        for prop in ["enabled", "timeout", "respectInhibitors"] {
            engine.register_native_property_listener(object, prop, |engine, object, _n, _v| {
                let _ = recompute_idle_monitor(engine, object);
            });
        }
    });

    let shortcut_reg = inhibitor_reg.clone();
    engine.register_native_factory("ShortcutInhibitor", move |engine, object| {
        shortcut_reg
            .borrow_mut()
            .shortcut_inhibitors
            .insert(object, InhibitorState::default());
        engine.register_native_method(object, "onWindowDestroyed", |engine, object, _args| {
            let _ = set_if_changed(engine, object, "window", QmlValue::Null);
            let _ = set_if_changed(engine, object, "active", QmlValue::Bool(false));
            Ok(QmlValue::Undefined)
        });
        for m in [
            "onWindowVisibilityChanged", "onWaylandWindowDestroyed",
            "onWaylandSurfaceCreated", "onWaylandSurfaceDestroyed",
            "onInhibitorActiveChanged",
        ] {
            engine.register_native_method(object, m, |engine, object, _args| {
                recompute_shortcut_inhibitor(engine, object);
                Ok(QmlValue::Undefined)
            });
        }
    });
}

fn register_toplevel_and_wm(engine: &mut Engine, reg: PlatformReg) {
    engine.register_native_factory("Toplevel", |engine, object| {
        engine.register_native_method(object, "activate", |engine, object, _args| {
            let _ = set_if_changed(engine, object, "activated", QmlValue::Bool(true));
            Ok(QmlValue::Undefined)
        });
        engine.register_native_method(object, "close", |engine, object, _args| {
            let _ = set_if_changed(engine, object, "visible", QmlValue::Bool(false));
            let _ = engine.emit_signal(object, "closed", Vec::new());
            Ok(QmlValue::Undefined)
        });
        engine.register_native_method(object, "onClosed", |_e, _o, _a| Ok(QmlValue::Undefined));
        engine.register_native_method(object, "setRectangle", |engine, object, args| {
            let rect = args.first().cloned().unwrap_or(QmlValue::Null);
            let _ = engine.set_property(object, "rectangle", rect);
            Ok(QmlValue::Undefined)
        });
        engine.register_native_method(object, "unsetRectangle", |engine, object, _args| {
            let _ = engine.set_property(object, "rectangle", QmlValue::Null);
            Ok(QmlValue::Undefined)
        });
        for m in ["onRectangleProxyConnected", "onRectangleProxyDestroyed"] {
            engine.register_native_method(object, m, |_e, _o, _a| Ok(QmlValue::Undefined));
        }
    });
    engine.register_native_factory("Windowset", |engine, object| {
        engine.register_native_method(object, "activate", |engine, object, _args| {
            let can = bool_prop(engine, object, "canActivate");
            if can {
                let _ = set_if_changed(engine, object, "active", QmlValue::Bool(true));
            }
            Ok(QmlValue::Undefined)
        });
        engine.register_native_method(object, "deactivate", |engine, object, _args| {
            let can = bool_prop(engine, object, "canDeactivate");
            if can {
                let _ = set_if_changed(engine, object, "active", QmlValue::Bool(false));
            }
            Ok(QmlValue::Undefined)
        });
        engine.register_native_method(object, "remove", |engine, object, _args| {
            let can = bool_prop(engine, object, "canRemove");
            if can {
                let _ = set_if_changed(engine, object, "canRemove", QmlValue::Bool(false));
                let _ = set_if_changed(engine, object, "shouldDisplay", QmlValue::Bool(false));
                let _ = engine.emit_signal(object, "closed", Vec::new());
            }
            Ok(QmlValue::Undefined)
        });
        engine.register_native_method(object, "setProjection", |engine, object, args| {
            let can = bool_prop(engine, object, "canSetProjection");
            if can {
                let _ = set_if_changed(
                    engine,
                    object,
                    "projection",
                    args.first().cloned().unwrap_or(QmlValue::Null),
                );
            }
            Ok(QmlValue::Undefined)
        });
    });
    for type_name in ["WindowsetProjection", "ScreenProjection"] {
        engine.register_native_factory(type_name, |_engine, _object| {});
    }

    let wm = engine
        .global_value("WindowManager")
        .and_then(|v| v.as_object())
        .unwrap_or_else(|| {
            let object = engine.create_object("WindowManager", None);
            engine.install_singleton("WindowManager", object);
            object
        });
    let _ = engine.set_property(wm, "windowsets", QmlValue::Array(Vec::new()));
    let _ = engine.set_property(wm, "windowsetProjections", QmlValue::Array(Vec::new()));
    let wm_reg = reg.clone();
    engine.register_native_method(wm, "screenProjection", {
        let reg = reg.clone();
        move |engine, wm, args| {
            let screen = args.first().cloned().unwrap_or(QmlValue::Null);
            let key = screen_key(&screen);
            let existing = reg
                .borrow()
                .projector
                .get(&wm)
                .and_then(|map| map.get(&key))
                .copied()
                .filter(|id| engine.object(*id).is_some());
            let projection = existing.unwrap_or_else(|| {
                let projection = engine.create_object("ScreenProjection", Some(wm));
                reg.borrow_mut()
                    .projector
                    .entry(wm)
                    .or_default()
                    .insert(key, projection);
                projection
            });
            let windowsets = engine
                .get_property(wm, "windowsets")
                .ok()
                .and_then(|v| v.as_array().map(|a| a.to_vec()))
                .unwrap_or_default();
            let _ = set_if_changed(
                engine,
                projection,
                "screens",
                QmlValue::Array(vec![screen]),
            );
            let _ = set_if_changed(
                engine,
                projection,
                "windowsets",
                QmlValue::Array(windowsets),
            );
            let _ = &wm_reg;
            Ok(QmlValue::Object(projection))
        }
    });
    register_wm_projection_sync(engine, reg, wm);
}

fn register_wm_projection_sync(engine: &mut Engine, reg: PlatformReg, wm: ObjectId) {
    let reg = reg.clone();
    engine.register_native_property_listener(wm, "windowsets", move |engine, object, _n, value| {
        let windowsets = value.as_array().map(|a| a.to_vec()).unwrap_or_default();
        let projections: Vec<ObjectId> = reg
            .borrow()
            .projector
            .get(&object)
            .map(|m| m.values().copied().collect())
            .unwrap_or_default();
        for projection in projections {
            if engine.object(projection).is_some() {
                let screens = engine
                    .get_property(projection, "screens")
                    .ok()
                    .and_then(|v| v.as_array().map(|a| a.to_vec()))
                    .unwrap_or_default();
                if screens.is_empty() {
                    continue;
                }
                let _ = set_if_changed(
                    engine,
                    projection,
                    "windowsets",
                    QmlValue::Array(windowsets.clone()),
                );
            }
        }
    });
}

fn run_platform_flush(engine: &mut Engine, reg: &PlatformReg) {
    // Idle inhibitors.
    let ids = engine.object_ids();
    for id in &ids {
        match engine.type_name(*id) {
            Some("IdleInhibitor") => { let _ = recompute_idle_inhibitor(engine, *id); }
            Some("ShortcutInhibitor") => { let _ = recompute_shortcut_inhibitor(engine, *id); }
            Some("IdleMonitor") => {
                let _ = recompute_idle_monitor(engine, *id);
            }
            Some("ScreencopyView") => {
                // Keep hasContent/sourceSize accurate when source object geometry changes.
                let source = engine
                    .get_property(*id, "captureSource")
                    .ok()
                    .filter(|v| !v.is_nullish());
                if source.is_some() {
                    let current = read_size(engine, *id, "sourceSize").unwrap_or((0.0, 0.0));
                    let src = source
                        .as_ref()
                        .and_then(|v| source_size(engine, v));
                    if let Some((w, h)) = src {
                        if current != (w, h) {
                            let _ = engine.emit_signal(*id, "sourceSizeChanged", Vec::new());
                        }
                    }
                }
            }
            _ => {}
        }
    }
    // Focus grab windows destroyed cleanup.
    let mut state = reg.borrow_mut();
    for grab in state.grabs.values_mut() {
        grab.windows.retain(|id| engine.object(*id).is_some());
    }
    drop(state);
    // Idle monitor timeout uses injectable engine clock; if no clock tick and
    // wall time passed, leave to explicit tick/reset for deterministic tests.
}

fn recompute_idle_inhibitor(engine: &mut Engine, object: ObjectId) -> bool {
    let enabled = bool_prop(engine, object, "enabled");
    let window = engine
        .get_property(object, "window")
        .ok()
        .and_then(|v| v.as_object())
        .filter(|id| engine.object(*id).is_some());
    let window_visible = window
        .map(|win| {
            engine
                .get_property(win, "visible")
                .ok()
                .map(|v| v.is_truthy())
                .unwrap_or(true)
        })
        .unwrap_or(false);
    let active = enabled && window.is_some() && window_visible;
    let _ = set_if_changed(engine, object, "inhibiting", QmlValue::Bool(active));
    active
}

fn any_idle_inhibited(engine: &Engine) -> bool {
    engine.object_ids().into_iter().any(|id| {
        engine.type_name(id) == Some("IdleInhibitor")
            && engine
                .get_property(id, "inhibiting")
                .ok()
                .map(|v| v.is_truthy())
                .unwrap_or(false)
    })
}

fn recompute_idle_monitor(engine: &mut Engine, object: ObjectId) -> bool {
    let enabled = bool_prop(engine, object, "enabled");
    let timeout = get_f64(engine, object, "timeout").unwrap_or(0.0);
    let respect = engine
        .get_property(object, "respectInhibitors")
        .ok()
        .map(|v| v.is_truthy())
        .unwrap_or(true);
    let idle = if !enabled || timeout <= 0.0 {
        false
    } else if respect && any_idle_inhibited(engine) {
        false
    } else {
        let start_clock = engine
            .get_property(object, "__last_activity")
            .ok()
            .and_then(|v| v.as_f64())
            .unwrap_or(0.0);
        let start_wall = engine
            .get_property(object, "__last_activity_wall")
            .ok()
            .and_then(|v| v.as_f64())
            .unwrap_or_else(wall_ms);
        let now_clock = engine.clock_ms();
        let now_wall = wall_ms();
        (now_clock - start_clock) >= timeout || (now_wall - start_wall) >= timeout
    };
    let changed = set_if_changed(engine, object, "isIdle", QmlValue::Bool(idle));
    if changed {
        let _ = engine.emit_signal(object, "isIdleChanged", Vec::new());
    }
    idle
}

fn recompute_shortcut_inhibitor(engine: &mut Engine, object: ObjectId) -> bool {
    let enabled = bool_prop(engine, object, "enabled");
    let window = engine
        .get_property(object, "window")
        .ok()
        .and_then(|v| v.as_object())
        .filter(|id| engine.object(*id).is_some());
    let visible = window
        .map(|win| {
            engine
                .get_property(win, "visible")
                .ok()
                .map(|v| v.is_truthy())
                .unwrap_or(true)
        })
        .unwrap_or(false);
    let active = enabled && window.is_some() && visible;
    let previous = bool_prop(engine, object, "active");
    let changed = set_if_changed(engine, object, "active", QmlValue::Bool(active));
    if changed {
        let _ = engine.emit_signal(object, "activeChanged", Vec::new());
        if previous && !active {
            let _ = engine.emit_signal(object, "cancelled", Vec::new());
        }
    }
    active
}

fn source_size(engine: &Engine, source: &QmlValue) -> Option<(f64, f64)> {
    match source {
        QmlValue::Map(map) => {
            let w = map
                .get("width")
                .or_else(|| map.get("w"))
                .and_then(QmlValue::as_f64)?;
            let h = map
                .get("height")
                .or_else(|| map.get("h"))
                .and_then(QmlValue::as_f64)?;
            Some((w, h))
        }
        QmlValue::Object(id) => {
            if engine.object(*id).is_none() {
                return None;
            }
            let w = engine
                .get_property(*id, "width")
                .ok()
                .and_then(|v| v.as_f64())?;
            let h = engine
                .get_property(*id, "height")
                .ok()
                .and_then(|v| v.as_f64())?;
            Some((w, h))
        }
        _ => None,
    }
}

fn read_size(engine: &Engine, object: ObjectId, prop: &str) -> Option<(f64, f64)> {
    match engine.get_property(object, prop).ok()? {
        QmlValue::Map(map) => Some((
            map.get("width").and_then(QmlValue::as_f64).unwrap_or(0.0),
            map.get("height").and_then(QmlValue::as_f64).unwrap_or(0.0),
        )),
        QmlValue::Object(id) => Some((
            engine.get_property(id, "width").ok().and_then(|v| v.as_f64()).unwrap_or(0.0),
            engine.get_property(id, "height").ok().and_then(|v| v.as_f64()).unwrap_or(0.0),
        )),
        _ => None,
    }
}

fn size_map(width: f64, height: f64) -> QmlValue {
    let mut map = BTreeMap::new();
    map.insert("width".into(), QmlValue::Number(width));
    map.insert("height".into(), QmlValue::Number(height));
    map.insert("w".into(), QmlValue::Number(width));
    map.insert("h".into(), QmlValue::Number(height));
    QmlValue::Map(map)
}

fn empty_model() -> QmlValue {
    let mut map = BTreeMap::new();
    map.insert("count".into(), QmlValue::Number(0.0));
    map.insert("values".into(), QmlValue::Array(Vec::new()));
    QmlValue::Map(map)
}

fn model_values(value: &QmlValue) -> Vec<QmlValue> {
    match value {
        QmlValue::Array(items) => items.clone(),
        QmlValue::Map(map) => map
            .get("values")
            .and_then(|v| v.as_array())
            .map(|v| v.to_vec())
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

fn screen_key(screen: &QmlValue) -> String {
    match screen {
        QmlValue::Map(map) => map
            .get("name")
            .map(QmlValue::to_js_string)
            .unwrap_or_default(),
        QmlValue::Object(_) => format!("{screen:?}"),
        QmlValue::String(text) => text.clone(),
        _ => "default".into(),
    }
}

fn wall_ms() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as f64)
        .unwrap_or(0.0)
}

fn bool_prop(engine: &Engine, object: ObjectId, name: &str) -> bool {
    engine
        .get_property(object, name)
        .ok()
        .map(|v| v.is_truthy())
        .unwrap_or(false)
}

fn get_f64(engine: &Engine, object: ObjectId, name: &str) -> Option<f64> {
    engine.get_property(object, name).ok().and_then(|v| v.as_f64())
}

fn set_if_changed(engine: &mut Engine, object: ObjectId, name: &str, value: QmlValue) -> bool {
    if engine.object(object).is_none() {
        return false;
    }
    if let Ok(existing) = engine.get_property(object, name) {
        if existing == value {
            return false;
        }
    }
    engine.set_property(object, name, value).map(|_| true).unwrap_or(false)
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
