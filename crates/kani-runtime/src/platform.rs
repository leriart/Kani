// SPDX-License-Identifier: AGPL-3.0-only
//! Platform service and Wayland surface models: Hyprland/I3 state, global
//! shortcuts, focus grabs, screencopy views, idle inhibitors/monitors,
//! shortcut inhibitors, toplevels and `Quickshell.WindowManager`.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::io::{Read, Write};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use qml_runtime::{Engine, ObjectId, QmlValue};
use qml_syntax::PropertyKind;

use crate::state::{
    ClipboardSelection, SharedState, WaylandProtocolAction,
};
use crate::types::{add_prop, mutate_type};

type PlatformReg = Rc<RefCell<PlatformState>>;

struct PlatformState {
    shorts_pressed: HashMap<ObjectId, bool>,
    grabs: HashMap<ObjectId, GrabState>,
    idle_monitors: HashMap<ObjectId, IdleMonitorState>,
    inhibitors: HashMap<ObjectId, InhibitorState>,
    shortcut_inhibitors: HashMap<ObjectId, InhibitorState>,
    projector: HashMap<ObjectId, HashMap<String, ObjectId>>,
    projection_screens: HashMap<ObjectId, Vec<QmlValue>>,
    projection_windowsets: HashMap<ObjectId, Vec<QmlValue>>,
    bridges_installed: bool,
    inhibitor_active: HashMap<ObjectId, bool>,
    shortcut_active: HashMap<ObjectId, bool>,
    monitor_emitted: HashMap<ObjectId, (u64, bool)>,
    screencopy_active: HashMap<ObjectId, bool>,
    shortcut_info: HashMap<ObjectId, (String, String, String)>,
    text_input_focused: Option<ObjectId>,
    text_input_state: Option<(String, u32, u32, [f64; 4])>,
    wm: WmRuntime,
}

impl PlatformState {
    fn new(shared: &SharedState) -> Self {
        let wm = WmRuntime::new(shared);
        Self {
            wm,
            ..Self::default()
        }
    }
}

impl Default for PlatformState {
    fn default() -> Self {
        Self {
            shorts_pressed: HashMap::new(),
            grabs: HashMap::new(),
            idle_monitors: HashMap::new(),
            inhibitors: HashMap::new(),
            shortcut_inhibitors: HashMap::new(),
            projector: HashMap::new(),
            projection_screens: HashMap::new(),
            projection_windowsets: HashMap::new(),
            bridges_installed: false,
            inhibitor_active: HashMap::new(),
            shortcut_active: HashMap::new(),
            monitor_emitted: HashMap::new(),
            screencopy_active: HashMap::new(),
            shortcut_info: HashMap::new(),
            text_input_focused: None,
            text_input_state: None,
            wm: WmRuntime::default(),
        }
    }
}

#[derive(Default)]
struct GrabState {
    active: bool,
    windows: Vec<ObjectId>,
}

#[derive(Default)]
struct IdleMonitorState {
    last_activity_ms: f64,
    forced_idle: Option<bool>,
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
    let reg: PlatformReg = Rc::new(RefCell::new(PlatformState::new(&shared)));
    register_hyprland_i3(engine, shared.clone(), reg.clone());
    register_shortcuts_and_grabs(engine, shared.clone(), reg.clone());
    register_screencopy(engine, shared.clone(), reg.clone());
    register_idle_and_shortcuts_inhibitors(engine, shared.clone(), reg.clone());
    register_toplevel_and_wm(engine, shared.clone(), reg.clone());
    ensure_platform_bridges(engine, &shared, &reg);

    {
        let reg = reg.clone();
        let shared = shared.clone();
        engine.register_native_flush_hook(move |engine| {
            run_platform_flush(engine, &shared, &reg);
        });
    }
    {
        let reg = reg.clone();
        let shared = shared.clone();
        engine.register_native_global_destroy_hook(move |_engine, object| {
            let Ok(mut state) = reg.try_borrow_mut() else {
                return;
            };
            let mut backend = shared.borrow_mut();
            let proto = &mut backend.wayland_protocol;
            if state.inhibitor_active.remove(&object) == Some(true) {
                proto.push(WaylandProtocolAction::IdleInhibit {
                    object: object.0,
                    surface: None,
                    active: false,
                    reason: None,
                });
            }
            if state.shortcut_active.remove(&object) == Some(true) {
                proto.push(WaylandProtocolAction::ShortcutInhibit {
                    object: object.0,
                    surface: None,
                    active: false,
                });
            }
            if state.idle_monitors.remove(&object).is_some() {
                proto.push(WaylandProtocolAction::IdleMonitorDestroy {
                    object: object.0,
                });
            }
            if let Some((name, _, _, _)) = proto.last_global_shortcuts.remove(&object.0) {
                proto.push(WaylandProtocolAction::GlobalShortcutUnbind {
                    object: object.0,
                    name,
                });
            }
            state.shortcut_info.remove(&object);
            if state.screencopy_active.remove(&object).is_some() {
                proto.push(WaylandProtocolAction::ScreencopyStop {
                    object: object.0,
                });
            }
            state.shorts_pressed.remove(&object);
            state.grabs.remove(&object);
            state.inhibitors.remove(&object);
            state.shortcut_inhibitors.remove(&object);
            state.projector.remove(&object);
            state.projection_screens.remove(&object);
            state.projection_windowsets.remove(&object);
            if state.text_input_focused == Some(object) {
                state.text_input_focused = None;
                proto.push(WaylandProtocolAction::TextInputDisable);
            }
            for windows in state.grabs.values_mut() {
                windows.windows.retain(|id| *id != object);
            }
        });
    }
}

fn register_hyprland_i3(engine: &mut Engine, shared: SharedState, reg: PlatformReg) {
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
        let reg = reg.clone();
        engine.register_native_method(hyprland, method, move |engine, object, _args| {
            request_wm_refresh(&reg);
            let _ = engine.emit_signal(object, "rawEvent", Vec::new());
            let _ = engine.emit_signal(object, "focusedMonitorChanged", Vec::new());
            let _ = engine.emit_signal(object, "focusedWorkspaceChanged", Vec::new());
            Ok(QmlValue::Undefined)
        });
    }
    {
        let reg = reg.clone();
        engine.register_native_method(hyprland, "dispatch", move |engine, _object, args| {
            let ok = hyprland_dispatch(&reg, engine, args);
            Ok(QmlValue::Bool(ok))
        });
    }

    // Hyprland model objects.
    for type_name in ["HyprlandMonitor", "HyprlandWorkspace", "HyprlandToplevel", "HyprlandEvent"] {
        let reg = reg.clone();
        engine.register_native_factory(type_name, move |engine, object| {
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
            {
                let reg = reg.clone();
                engine.register_native_method(object, "activate", move |engine, object, _args| {
                    let wm_id = engine
                        .get_property(object, "__wmId")
                        .ok()
                        .map(|v| v.to_js_string())
                        .filter(|s| !s.is_empty());
                    if let Some(id) = wm_id {
                        let _ = send_wm_action(&reg, WmAction::ActivateWorkspace(id));
                    }
                    let _ = set_if_changed(engine, object, "active", QmlValue::Bool(true));
                    let _ = set_if_changed(engine, object, "focused", QmlValue::Bool(true));
                    let _ = set_if_changed(engine, object, "activated", QmlValue::Bool(true));
                    let _ = engine.emit_signal(object, "activeChanged", Vec::new());
                    Ok(QmlValue::Undefined)
                });
            }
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
    {
        let reg = reg.clone();
        engine.register_native_method(i3, "dispatch", move |engine, _object, args| {
            let ok = i3_dispatch(&reg, engine, args);
            Ok(QmlValue::Bool(ok))
        });
    }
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
        let reg = reg.clone();
        engine.register_native_method(i3, method, move |engine, object, _args| {
            request_wm_refresh(&reg);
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
    let reg_i3ws = reg.clone();
    engine.register_native_factory("I3Workspace", move |engine, object| {
        engine.register_native_method(object, "onMonitorDestroyed", |_e, _o, _a| Ok(QmlValue::Undefined));
        let reg = reg_i3ws.clone();
        engine.register_native_method(object, "activate", move |engine, object, _args| {
            let wm_id = engine
                .get_property(object, "__wmId")
                .ok()
                .map(|v| v.to_js_string())
                .filter(|s| !s.is_empty());
            if let Some(id) = wm_id {
                let _ = send_wm_action(&reg, WmAction::ActivateWorkspace(id));
            }
            let _ = set_if_changed(engine, object, "active", QmlValue::Bool(true));
            let _ = set_if_changed(engine, object, "focused", QmlValue::Bool(true));
            let _ = engine.emit_signal(object, "activeChanged", Vec::new());
            Ok(QmlValue::Undefined)
        });
    });
}

fn register_shortcuts_and_grabs(engine: &mut Engine, shared: SharedState, reg: PlatformReg) {
    let shortcut_reg = reg.clone();
    let shortcut_reg_inner = reg.clone();
    let shortcut_shared = shared.clone();
    engine.register_native_factory("GlobalShortcut", move |engine, object| {
        shortcut_reg.borrow_mut().shorts_pressed.insert(object, false);
        for prop in ["name", "description", "triggerDescription", "appid"] {
            let shared = shortcut_shared.clone();
            engine.register_native_property_listener(object, prop, move |engine, object, _n, _v| {
                sync_global_shortcut(engine, object, &shared);
            });
        }
        for (method, pressed) in [
            ("onPressed", true), ("press", true), ("onReleased", false), ("release", false),
        ] {
            let reg = shortcut_reg_inner.clone();
            let shared = shortcut_shared.clone();
            engine.register_native_method(object, method, move |engine, object, _args| {
                sync_global_shortcut(engine, object, &shared);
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
                    let name = engine
                        .get_property(object, "name")
                        .ok()
                        .map(|v| v.to_js_string())
                        .unwrap_or_default();
                    let mut backend = shared.borrow_mut();
                    if !backend.wayland_protocol.syncing {
                        backend
                            .wayland_protocol
                            .push(WaylandProtocolAction::GlobalShortcutState {
                                object: object.0,
                                name: name.clone(),
                                pressed,
                            });
                    }
                    if let Some(info) = backend.wayland_protocol.last_global_shortcuts.get_mut(&object.0) {
                        info.3 = pressed;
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

fn register_screencopy(engine: &mut Engine, shared: SharedState, reg: PlatformReg) {
    engine.register_native_factory("ScreencopyView", move |engine, object| {
        let reg = reg.clone();
        let shared = shared.clone();
        let refresh = |engine: &mut Engine, object: ObjectId| {
            let source = engine
                .get_property(object, "captureSource")
                .ok()
                .filter(|v| !v.is_nullish());
            let live_valid = bool_prop(engine, object, "__kani_frame_valid");
            let src_size = if live_valid {
                Some((
                    get_f64(engine, object, "__kani_frame_width").unwrap_or(0.0),
                    get_f64(engine, object, "__kani_frame_height").unwrap_or(0.0),
                ))
            } else {
                source.as_ref().and_then(|v| source_size(engine, v))
            };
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
            let has_content = if live_valid {
                bool_prop(engine, object, "__kani_frame_has_content") && w > 0.0 && h > 0.0
            } else {
                source.is_some() && w > 0.0 && h > 0.0
            };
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
        let emit_request = |engine: &mut Engine, object: ObjectId, reg: &PlatformReg, shared: &SharedState, force: bool| {
            let source = engine
                .get_property(object, "captureSource")
                .ok()
                .filter(|v| !v.is_nullish());
            let Some(source) = source else {
                return;
            };
            let live = bool_prop(engine, object, "live");
            let paint_cursor = bool_prop(engine, object, "paintCursor");
            let already = reg.borrow().screencopy_active.get(&object).copied().unwrap_or(false);
            if !force && already {
                return;
            }
            if !force && !live {
                return;
            }
            if shared.borrow().wayland_protocol.syncing {
                return;
            }
            let target = source_name(engine, &source);
            let constraint = read_size(engine, object, "constraintSize");
            let (width, height) = constraint
                .map(|(w, h)| (Some(w.max(0.0) as u32), Some(h.max(0.0) as u32)))
                .unwrap_or((None, None));
            reg.borrow_mut().screencopy_active.insert(object, true);
            shared
                .borrow_mut()
                .wayland_protocol
                .last_screencopy
                .insert(object.0, true);
            shared
                .borrow_mut()
                .wayland_protocol
                .push(WaylandProtocolAction::ScreencopyRequest {
                    object: object.0,
                    target,
                    live,
                    paint_cursor,
                    width,
                    height,
                });
        };
        for prop in ["captureSource", "constraintSize", "live"] {
            let refresh = refresh;
            let reg = reg.clone();
            let shared = shared.clone();
            let emit_request = emit_request;
            engine.register_native_property_listener(object, prop, move |engine, object, _n, _v| {
                refresh(engine, object);
                if prop == "live" {
                    let _ = engine.emit_signal(object, "liveChanged", Vec::new());
                    if !bool_prop(engine, object, "live") {
                        let was = reg.borrow_mut().screencopy_active.remove(&object).is_some();
                        if was {
                            shared
                                .borrow_mut()
                                .wayland_protocol
                                .last_screencopy
                                .insert(object.0, false);
                            shared
                                .borrow_mut()
                                .wayland_protocol
                                .push(WaylandProtocolAction::ScreencopyStop {
                                    object: object.0,
                                });
                        }
                    }
                }
                emit_request(engine, object, &reg, &shared, false);
            });
        }
        {
            let shared = shared.clone();
            engine.register_native_property_listener(object, "paintCursor", move |engine, object, _n, _v| {
                let _ = engine.emit_signal(object, "paintCursorsChanged", Vec::new());
                let _ = shared;
            });
        }
        {
            let refresh = refresh;
            let reg = reg.clone();
            let shared = shared.clone();
            let emit_request = emit_request;
            engine.register_native_method(object, "captureFrame", move |engine, object, _args| {
                let source = engine
                    .get_property(object, "captureSource")
                    .ok()
                    .filter(|v| !v.is_nullish());
                if source.is_none() {
                    return Ok(QmlValue::Undefined);
                }
                refresh(engine, object);
                emit_request(engine, object, &reg, &shared, true);
                let live = bool_prop(engine, object, "live");
                if !live {
                    let _ = engine.emit_signal(object, "stopped", Vec::new());
                }
                Ok(QmlValue::Undefined)
            });
        }
        {
            let reg = reg.clone();
            let shared = shared.clone();
            engine.register_native_method(object, "destroyContextWithUpdate", move |engine, object, _args| {
                let _ = set_if_changed(engine, object, "__kani_frame_valid", QmlValue::Bool(false));
                let _ = set_if_changed(engine, object, "__kani_frame_has_content", QmlValue::Bool(false));
                let _ = set_if_changed(engine, object, "hasContent", QmlValue::Bool(false));
                let _ = set_if_changed(engine, object, "sourceSize", size_map(0.0, 0.0));
                let _ = engine.emit_signal(object, "hasContentChanged", Vec::new());
                let _ = engine.emit_signal(object, "sourceSizeChanged", Vec::new());
                let _ = engine.emit_signal(object, "stopped", Vec::new());
                let was = reg.borrow_mut().screencopy_active.remove(&object).is_some();
                if was || shared.borrow().wayland_protocol.last_screencopy.get(&object.0).copied().unwrap_or(false) {
                    shared.borrow_mut().wayland_protocol.last_screencopy.insert(object.0, false);
                    shared.borrow_mut().wayland_protocol.push(WaylandProtocolAction::ScreencopyStop {
                        object: object.0,
                    });
                }
                Ok(QmlValue::Undefined)
            });
        }
        for m in ["onBuffersReady", "onCaptureSourceDestroyed", "onFrameCaptured"] {
            engine.register_native_method(object, m, |_e, _o, _a| Ok(QmlValue::Undefined));
        }
        refresh(engine, object);
    });
}

fn register_idle_and_shortcuts_inhibitors(engine: &mut Engine, shared: SharedState, reg: PlatformReg) {
    let idle_reg = reg.clone();
    let idle_shared = shared.clone();
    engine.register_native_factory("IdleInhibitor", move |engine, object| {
        idle_reg.borrow_mut().inhibitors.insert(object, InhibitorState::default());
        let reg_for_destroy = idle_reg.clone();
        let shared_for_destroy = idle_shared.clone();
        engine.register_native_method(object, "onWindowDestroyed", move |engine, object, _args| {
            let _ = set_if_changed(engine, object, "window", QmlValue::Null);
            let _ = set_if_changed(engine, object, "inhibiting", QmlValue::Bool(false));
            let was = reg_for_destroy
                .borrow_mut()
                .inhibitor_active
                .remove(&object)
                .unwrap_or(false);
            if was {
                shared_for_destroy
                    .borrow_mut()
                    .wayland_protocol
                    .push(WaylandProtocolAction::IdleInhibit {
                        object: object.0,
                        surface: None,
                        active: false,
                        reason: None,
                    });
            }
            Ok(QmlValue::Undefined)
        });
        for m in [
            "onWaylandSurfaceCreated", "onWaylandSurfaceDestroyed",
            "onWaylandWindowDestroyed", "onWindowVisibilityChanged",
        ] {
            let reg = idle_reg.clone();
            let shared = idle_shared.clone();
            engine.register_native_method(object, m, move |engine, object, _args| {
                recompute_idle_inhibitor(engine, object, &shared, &reg);
                Ok(QmlValue::Undefined)
            });
        }
        for prop in ["enabled", "window"] {
            let reg = idle_reg.clone();
            let shared = idle_shared.clone();
            engine.register_native_property_listener(object, prop, move |engine, object, _n, _v| {
                let _ = set_if_changed(engine, object, "__kani_forced_inhibiting", QmlValue::Undefined);
                recompute_idle_inhibitor(engine, object, &shared, &reg);
            });
        }
    });

    let monitor_reg = reg.clone();
    let monitor_shared = shared.clone();
    engine.register_native_factory("IdleMonitor", move |engine, object| {
        let wall = wall_ms();
        monitor_reg.borrow_mut().idle_monitors.insert(
            object,
            IdleMonitorState {
                last_activity_ms: engine.clock_ms(),
                forced_idle: None,
            },
        );
        let _ = engine.set_property(object, "__last_activity", QmlValue::Number(engine.clock_ms()));
        let _ = engine.set_property(object, "__last_activity_wall", QmlValue::Number(wall));
        {
            let reg = monitor_reg.clone();
            let shared = monitor_shared.clone();
            engine.register_native_method(object, "reset", move |engine, object, _args| {
                if let Some(st) = reg.borrow_mut().idle_monitors.get_mut(&object) {
                    st.last_activity_ms = engine.clock_ms();
                    st.forced_idle = None;
                }
                let _ = set_if_changed(engine, object, "__kani_forced_idle", QmlValue::Undefined);
                let _ = engine.set_property(object, "__last_activity", QmlValue::Number(engine.clock_ms()));
                let _ = engine.set_property(object, "__last_activity_wall", QmlValue::Number(wall_ms()));
                let _ = set_if_changed(engine, object, "isIdle", QmlValue::Bool(false));
                let _ = recompute_idle_monitor(engine, object, &shared, &reg);
                Ok(QmlValue::Undefined)
            });
        }
        for prop in ["enabled", "timeout", "respectInhibitors"] {
            let reg = monitor_reg.clone();
            let shared = monitor_shared.clone();
            engine.register_native_property_listener(object, prop, move |engine, object, _n, _v| {
                let _ = recompute_idle_monitor(engine, object, &shared, &reg);
            });
        }
    });

    let shortcut_reg = reg.clone();
    let shortcut_shared = shared.clone();
    engine.register_native_factory("ShortcutInhibitor", move |engine, object| {
        shortcut_reg
            .borrow_mut()
            .shortcut_inhibitors
            .insert(object, InhibitorState::default());
        let reg_for_destroy = shortcut_reg.clone();
        let shared_for_destroy = shortcut_shared.clone();
        engine.register_native_method(object, "onWindowDestroyed", move |engine, object, _args| {
            let _ = set_if_changed(engine, object, "window", QmlValue::Null);
            let _ = set_if_changed(engine, object, "active", QmlValue::Bool(false));
            let was = reg_for_destroy
                .borrow_mut()
                .shortcut_active
                .remove(&object)
                .unwrap_or(false);
            if was {
                shared_for_destroy
                    .borrow_mut()
                    .wayland_protocol
                    .push(WaylandProtocolAction::ShortcutInhibit {
                        object: object.0,
                        surface: None,
                        active: false,
                    });
            }
            Ok(QmlValue::Undefined)
        });
        for m in [
            "onWindowVisibilityChanged", "onWaylandWindowDestroyed",
            "onWaylandSurfaceCreated", "onWaylandSurfaceDestroyed",
            "onInhibitorActiveChanged",
        ] {
            let reg = shortcut_reg.clone();
            let shared = shortcut_shared.clone();
            engine.register_native_method(object, m, move |engine, object, _args| {
                recompute_shortcut_inhibitor(engine, object, &shared, &reg);
                Ok(QmlValue::Undefined)
            });
        }
        for prop in ["enabled", "window"] {
            let reg = shortcut_reg.clone();
            let shared = shortcut_shared.clone();
            engine.register_native_property_listener(object, prop, move |engine, object, _n, _v| {
                let _ = set_if_changed(engine, object, "__kani_forced_active", QmlValue::Undefined);
                recompute_shortcut_inhibitor(engine, object, &shared, &reg);
            });
        }
    });
}

fn register_toplevel_and_wm(engine: &mut Engine, shared: SharedState, reg: PlatformReg) {
    let toplevel_shared = shared.clone();
    let toplevel_reg = reg.clone();
    engine.register_native_factory("Toplevel", move |engine, object| {
        let shared_activate = toplevel_shared.clone();
        let reg_activate = toplevel_reg.clone();
        engine.register_native_method(object, "activate", move |engine, object, _args| {
            let wm_id = engine
                .get_property(object, "__wmId")
                .ok()
                .map(|v| v.to_js_string())
                .filter(|s| !s.is_empty());
            if let Some(id) = wm_id {
                let _ = send_wm_action(&reg_activate, WmAction::ActivateToplevel(id));
            }
            let _ = set_if_changed(engine, object, "activated", QmlValue::Bool(true));
            let _ = engine.emit_signal(object, "activatedChanged", Vec::new());
            let title = text_prop(engine, object, "title");
            let app_id = text_prop(engine, object, "appId");
            if !shared_activate.borrow().wayland_protocol.syncing {
                shared_activate
                    .borrow_mut()
                    .wayland_protocol
                    .push(WaylandProtocolAction::ToplevelActivate {
                        object: object.0,
                        title,
                        app_id,
                    });
            }
            Ok(QmlValue::Undefined)
        });
        let shared_close = toplevel_shared.clone();
        let reg_close = toplevel_reg.clone();
        engine.register_native_method(object, "close", move |engine, object, _args| {
            let wm_id = engine
                .get_property(object, "__wmId")
                .ok()
                .map(|v| v.to_js_string())
                .filter(|s| !s.is_empty());
            if let Some(id) = wm_id {
                let _ = send_wm_action(&reg_close, WmAction::CloseToplevel(id));
            }
            let _ = set_if_changed(engine, object, "visible", QmlValue::Bool(false));
            let _ = engine.emit_signal(object, "closed", Vec::new());
            let title = text_prop(engine, object, "title");
            let app_id = text_prop(engine, object, "appId");
            if !shared_close.borrow().wayland_protocol.syncing {
                shared_close
                    .borrow_mut()
                    .wayland_protocol
                    .push(WaylandProtocolAction::ToplevelClose {
                        object: object.0,
                        title,
                        app_id,
                    });
            }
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
    let windowset_shared = shared.clone();
    let windowset_reg = reg.clone();
    engine.register_native_factory("Windowset", move |engine, object| {
        let shared_activate = windowset_shared.clone();
        let reg_activate = windowset_reg.clone();
        engine.register_native_method(object, "activate", move |engine, object, _args| {
            let can = bool_prop(engine, object, "canActivate");
            if can {
                let wm_id = engine
                    .get_property(object, "__wmId")
                    .ok()
                    .map(|v| v.to_js_string())
                    .filter(|s| !s.is_empty());
                let action_id = wm_id
                    .clone()
                    .unwrap_or_else(|| text_prop(engine, object, "id"));
                if let Some(id) = wm_id {
                    let _ = send_wm_action(&reg_activate, WmAction::ActivateWorkspace(id));
                }
                let _ = set_if_changed(engine, object, "active", QmlValue::Bool(true));
                let _ = engine.emit_signal(object, "activeChanged", Vec::new());
                if !shared_activate.borrow().wayland_protocol.syncing {
                    shared_activate
                        .borrow_mut()
                        .wayland_protocol
                        .push(WaylandProtocolAction::WindowSetActivate {
                            object: object.0,
                            id: action_id,
                        });
                }
            }
            Ok(QmlValue::Undefined)
        });
        let shared_deactivate = windowset_shared.clone();
        let reg_deactivate = windowset_reg.clone();
        engine.register_native_method(object, "deactivate", move |engine, object, _args| {
            let can = bool_prop(engine, object, "canDeactivate");
            if can {
                let wm_id = engine
                    .get_property(object, "__wmId")
                    .ok()
                    .map(|v| v.to_js_string())
                    .filter(|s| !s.is_empty());
                let action_id = wm_id
                    .clone()
                    .unwrap_or_else(|| text_prop(engine, object, "id"));
                if let Some(id) = wm_id {
                    let _ = send_wm_action(
                        &reg_deactivate,
                        WmAction::DeactivateWorkspace(id),
                    );
                }
                let _ = set_if_changed(engine, object, "active", QmlValue::Bool(false));
                let _ = engine.emit_signal(object, "activeChanged", Vec::new());
                if !shared_deactivate.borrow().wayland_protocol.syncing {
                    shared_deactivate
                        .borrow_mut()
                        .wayland_protocol
                        .push(WaylandProtocolAction::WindowSetDeactivate {
                            object: object.0,
                            id: action_id,
                        });
                }
            }
            Ok(QmlValue::Undefined)
        });
        let reg_remove = windowset_reg.clone();
        engine.register_native_method(object, "remove", move |engine, object, _args| {
            let can = bool_prop(engine, object, "canRemove");
            if can {
                let id = engine
                    .get_property(object, "__wmId")
                    .ok()
                    .map(|v| v.to_js_string())
                    .unwrap_or_default();
                if !id.is_empty() {
                    let _ = send_wm_action(&reg_remove, WmAction::RemoveWorkspace(id));
                }
                let _ = set_if_changed(engine, object, "canRemove", QmlValue::Bool(false));
                let _ = set_if_changed(engine, object, "shouldDisplay", QmlValue::Bool(false));
                let _ = engine.emit_signal(object, "canRemoveChanged", Vec::new());
                let _ = engine.emit_signal(object, "shouldDisplayChanged", Vec::new());
                let _ = engine.emit_signal(object, "closed", Vec::new());
            }
            Ok(QmlValue::Undefined)
        });
        let reg_projection = windowset_reg.clone();
        engine.register_native_method(object, "setProjection", move |engine, object, args| {
            let can = bool_prop(engine, object, "canSetProjection");
            if can {
                let value = args.first().cloned().unwrap_or(QmlValue::Null);
                let projection_id = match &value {
                    QmlValue::Object(id) => engine
                        .get_property(*id, "__wmId")
                        .ok()
                        .map(|v| v.to_js_string())
                        .or_else(|| {
                            engine
                                .get_property(*id, "id")
                                .ok()
                                .map(|v| v.to_js_string())
                        })
                        .unwrap_or_default(),
                    QmlValue::String(text) => text.clone(),
                    QmlValue::Map(map) => map
                        .get("id")
                        .map(QmlValue::to_js_string)
                        .unwrap_or_default(),
                    _ => String::new(),
                };
                let ws_id = engine
                    .get_property(object, "__wmId")
                    .ok()
                    .map(|v| v.to_js_string())
                    .unwrap_or_default();
                if !ws_id.is_empty() && !projection_id.is_empty() {
                    let _ = send_wm_action(
                        &reg_projection,
                        WmAction::SetProjection {
                            workspace: ws_id,
                            projection: projection_id,
                        },
                    );
                }
                let _ = set_if_changed(engine, object, "projection", value);
                let _ = engine.emit_signal(object, "projectionChanged", Vec::new());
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
    engine.register_native_method(wm, "screenProjection", {
        let reg = reg.clone();
        move |engine, wm, args| {
            let screen = args.first().cloned().unwrap_or(QmlValue::Null);
            let screen_name = screen_display_name(engine, &screen);
            let key = if screen_name.is_empty() {
                screen_key(&screen)
            } else {
                screen_name.clone()
            };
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
                    .insert(key.clone(), projection);
                projection
            });
            let mut windowsets = {
                let guard = reg.borrow();
                let snapshot = &guard.wm.snapshot;
                let matching_projection = snapshot.projections.iter().find(|p| {
                    p.screens.iter().any(|s| s == &screen_name)
                });
                let ids: Option<Vec<String>> = matching_projection.map(|p| p.windowsets.clone());
                let windowsets = &snapshot.windowsets;
                let filtered: Vec<&WmWindowset> = match &ids {
                    Some(ids) if !ids.is_empty() => windowsets
                        .iter()
                        .filter(|ws| ids.iter().any(|id| id == &ws.id))
                        .collect(),
                    Some(_) => Vec::new(),
                    None => windowsets.iter().collect(),
                };
                filtered
                    .iter()
                    .filter_map(|ws| guard.wm.wm_windowsets.get(&ws.id).copied())
                    .collect::<Vec<_>>()
            };
            if windowsets.is_empty() {
                windowsets = engine
                    .get_property(wm, "windowsets")
                    .ok()
                    .and_then(|v| v.as_array().map(|a| a.to_vec()))
                    .unwrap_or_default()
                    .into_iter()
                    .filter_map(|v| v.as_object())
                    .collect();
            }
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
                QmlValue::Array(windowsets.into_iter().map(QmlValue::Object).collect()),
            );
            let _ = engine.emit_signal(projection, "windowsetsChanged", Vec::new());
            Ok(QmlValue::Object(projection))
        }
    });
    // ToplevelManager singleton (Quickshell.Wayland).
    let tm = engine
        .global_value("ToplevelManager")
        .and_then(|v| v.as_object())
        .unwrap_or_else(|| {
            let object = engine.create_object("ToplevelManager", None);
            engine.install_singleton("ToplevelManager", object);
            object
        });
    let _ = engine.set_property(tm, "toplevels", empty_model());
    let _ = engine.set_property(tm, "activeToplevel", QmlValue::Null);
    register_wm_projection_sync(engine, reg, wm);
}

fn register_wm_projection_sync(engine: &mut Engine, reg: PlatformReg, wm: ObjectId) {
    let reg = reg.clone();
    engine.register_native_property_listener(wm, "windowsets", move |engine, object, _n, value| {
        let windowsets = value.as_array().map(|a| a.to_vec()).unwrap_or_default();
        let projections: Vec<ObjectId> = reg
            .try_borrow()
            .ok()
            .and_then(|state| state.projector.get(&object).cloned())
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

fn run_platform_flush(engine: &mut Engine, shared: &SharedState, reg: &PlatformReg) {
    ensure_platform_bridges(engine, shared, reg);
    let messages: Vec<WmMessage> = {
        let guard = reg.borrow();
        let inbox = guard.wm.inbox.clone();
        let mut inbox = inbox.lock().unwrap();
        inbox.drain(..).collect()
    };
    if !messages.is_empty() {
        let mut state = reg.borrow_mut();
        apply_wm_messages(engine, &mut state, messages);
    }
    // Idle inhibitors, monitors, shortcut inhibitors and screencopy views.
    let ids = engine.object_ids();
    for id in &ids {
        match engine.type_name(*id) {
            Some("IdleInhibitor") => { let _ = recompute_idle_inhibitor(engine, *id, shared, reg); }
            Some("ShortcutInhibitor") => { let _ = recompute_shortcut_inhibitor(engine, *id, shared, reg); }
            Some("IdleMonitor") => {
                let _ = recompute_idle_monitor(engine, *id, shared, reg);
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
            Some("GlobalShortcut") => {
                sync_global_shortcut(engine, *id, shared);
            }
            _ => {}
        }
    }
    sync_text_input_focus(engine, shared, reg);
    // Focus grab windows destroyed cleanup.
    let mut state = reg.borrow_mut();
    for grab in state.grabs.values_mut() {
        grab.windows.retain(|id| engine.object(*id).is_some());
    }
    drop(state);
    // Idle monitor timeout uses injectable engine clock; if no clock tick and
    // wall time passed, leave to explicit tick/reset for deterministic tests.
}

fn ensure_platform_bridges(engine: &mut Engine, shared: &SharedState, reg: &PlatformReg) {
    if reg.borrow().bridges_installed {
        return;
    }
    let Some(QmlValue::Object(clipboard)) = engine.global_value("Clipboard") else {
        return;
    };
    reg.borrow_mut().bridges_installed = true;
    {
        let shared = shared.clone();
        engine.register_native_property_listener(clipboard, "text", move |engine, object, _n, value| {
            if shared.borrow().wayland_protocol.syncing {
                return;
            }
            let text = value.to_js_string();
            let duplicate = {
                let backend = shared.borrow();
                backend.wayland_protocol.last_clipboard_action
                    == Some((text.clone(), ClipboardSelection::Clipboard))
            };
            if duplicate {
                return;
            }
            let mut backend = shared.borrow_mut();
            backend.wayland_protocol.last_clipboard_action =
                Some((text.clone(), ClipboardSelection::Clipboard));
            backend.wayland_protocol.last_clipboard_text = text.clone();
            let action = if text.is_empty() {
                WaylandProtocolAction::ClipboardClear {
                    selection: ClipboardSelection::Clipboard,
                }
            } else {
                WaylandProtocolAction::ClipboardCopy {
                    text: text.clone(),
                    selection: ClipboardSelection::Clipboard,
                }
            };
            backend.wayland_protocol.push(action);
            let _ = (engine, object);
        });
    }
    for prop in ["selectionText", "selection"] {
        let shared = shared.clone();
        engine.register_native_property_listener(clipboard, prop, move |engine, _object, name, value| {
            if prop != "selectionText" && name != "selectionText" {
                return;
            }
            if shared.borrow().wayland_protocol.syncing {
                return;
            }
            let text = value.to_js_string();
            let duplicate = {
                let backend = shared.borrow();
                backend.wayland_protocol.last_clipboard_action
                    == Some((text.clone(), ClipboardSelection::Primary))
            };
            if duplicate {
                return;
            }
            let mut backend = shared.borrow_mut();
            backend.wayland_protocol.last_clipboard_action =
                Some((text.clone(), ClipboardSelection::Primary));
            backend.wayland_protocol.last_selection_text = text.clone();
            let action = if text.is_empty() {
                WaylandProtocolAction::ClipboardClear {
                    selection: ClipboardSelection::Primary,
                }
            } else {
                WaylandProtocolAction::ClipboardCopy {
                    text: text.clone(),
                    selection: ClipboardSelection::Primary,
                }
            };
            backend.wayland_protocol.push(action);
            let _ = engine;
        });
    }
    if let Some(QmlValue::Object(history)) = engine.global_value("ClipboardHistory") {
        let shared = shared.clone();
        engine.register_native_property_listener(history, "count", move |_engine, _object, _n, value| {
            if shared.borrow().wayland_protocol.syncing {
                return;
            }
            let count = value.as_f64().unwrap_or(0.0).max(0.0) as usize;
            let mut backend = shared.borrow_mut();
            let previous = backend.wayland_protocol.last_history_count;
            backend.wayland_protocol.last_history_count = count;
            if count == 0 && previous > 0 {
                backend
                    .wayland_protocol
                    .push(WaylandProtocolAction::ClipboardHistoryClear);
            }
        });
    }
}

fn sync_text_input_focus(engine: &mut Engine, shared: &SharedState, reg: &PlatformReg) {
    if shared.borrow().wayland_protocol.syncing {
        return;
    }
    let focused = engine.object_ids().into_iter().find(|id| {
        engine.type_name(*id) == Some("TextInput") && {
            let active = bool_prop(engine, *id, "activeFocus");
            let focus = bool_prop(engine, *id, "focus");
            active || focus
        }
    });
    let previous = reg.borrow().text_input_focused;
    if focused == previous {
        if let Some(id) = focused {
            let text = text_prop(engine, id, "text");
            let cursor = get_f64(engine, id, "cursorPosition").unwrap_or(0.0).max(0.0) as u32;
            let anchor = get_f64(engine, id, "selectionStart").unwrap_or(cursor as f64).max(0.0) as u32;
            let rect = [
                get_f64(engine, id, "x").unwrap_or(0.0),
                get_f64(engine, id, "y").unwrap_or(0.0),
                get_f64(engine, id, "width").unwrap_or(0.0),
                get_f64(engine, id, "height").unwrap_or(0.0),
            ];
            let current = (text.clone(), cursor, anchor, rect);
            let changed = reg.borrow().text_input_state.as_ref() != Some(&current);
            if changed {
                reg.borrow_mut().text_input_state = Some(current);
                shared
                    .borrow_mut()
                    .wayland_protocol
                    .push(WaylandProtocolAction::TextInputUpdate {
                        surrounding: Some(text),
                        cursor,
                        anchor,
                        cursor_rect: Some(rect),
                        hint: 0,
                        purpose: 0,
                    });
            }
        }
        return;
    }
    if previous.is_some() {
        shared
            .borrow_mut()
            .wayland_protocol
            .push(WaylandProtocolAction::TextInputDisable);
    }
    if let Some(id) = focused {
        let text = text_prop(engine, id, "text");
        let cursor = get_f64(engine, id, "cursorPosition").unwrap_or(0.0).max(0.0) as u32;
        let anchor = get_f64(engine, id, "selectionStart").unwrap_or(cursor as f64).max(0.0) as u32;
        let rect = [
            get_f64(engine, id, "x").unwrap_or(0.0),
            get_f64(engine, id, "y").unwrap_or(0.0),
            get_f64(engine, id, "width").unwrap_or(0.0),
            get_f64(engine, id, "height").unwrap_or(0.0),
        ];
        reg.borrow_mut().text_input_state = Some((text.clone(), cursor, anchor, rect));
        shared
            .borrow_mut()
            .wayland_protocol
            .push(WaylandProtocolAction::TextInputEnable {
                surrounding: Some(text),
                cursor,
                anchor,
                cursor_rect: Some(rect),
                hint: 0,
                purpose: 0,
            });
    } else {
        reg.borrow_mut().text_input_state = None;
    }
    reg.borrow_mut().text_input_focused = focused;
}

fn sync_global_shortcut(engine: &Engine, object: ObjectId, shared: &SharedState) {
    let name = text_prop(engine, object, "name");
    if name.is_empty() {
        return;
    }
    let description = text_prop(engine, object, "description");
    let trigger = text_prop(engine, object, "triggerDescription");
    let pressed = bool_prop(engine, object, "pressed");
    let appid = text_prop(engine, object, "appid");
    let trigger = if trigger.is_empty() { appid } else { trigger };
    let mut backend = shared.borrow_mut();
    if backend.wayland_protocol.syncing {
        backend
            .wayland_protocol
            .last_global_shortcuts
            .insert(object.0, (name, description, trigger, pressed));
        return;
    }
    let previous = backend
        .wayland_protocol
        .last_global_shortcuts
        .get(&object.0)
        .cloned();
    let same = previous
        .as_ref()
        .is_some_and(|p| p.0 == name && p.1 == description && p.2 == trigger);
    if same {
        return;
    }
    if let Some((old_name, _, _, _)) = previous {
        if old_name != name {
            backend
                .wayland_protocol
                .push(WaylandProtocolAction::GlobalShortcutUnbind {
                    object: object.0,
                    name: old_name,
                });
        }
    }
    backend
        .wayland_protocol
        .last_global_shortcuts
        .insert(object.0, (name.clone(), description.clone(), trigger.clone(), pressed));
    backend
        .wayland_protocol
        .push(WaylandProtocolAction::GlobalShortcutBind {
            object: object.0,
            name,
            description,
            trigger,
        });
}

fn recompute_idle_inhibitor(
    engine: &mut Engine,
    object: ObjectId,
    shared: &SharedState,
    reg: &PlatformReg,
) -> bool {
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
    let base = enabled && window.is_some() && window_visible;
    let forced = engine
        .get_property(object, "__kani_forced_inhibiting")
        .ok()
        .and_then(|value| match value {
            QmlValue::Bool(value) => Some(value),
            _ => None,
        });
    let active = forced.map(|forced| forced && base).unwrap_or(base);
    let _ = set_if_changed(engine, object, "inhibiting", QmlValue::Bool(active));
    let previous = reg.borrow().inhibitor_active.get(&object).copied();
    if previous != Some(active) && (active || previous == Some(true)) {
        reg.borrow_mut().inhibitor_active.insert(object, active);
        if !shared.borrow().wayland_protocol.syncing {
            let reason = engine
                .get_property(object, "__kani_reason")
                .ok()
                .filter(|v| !v.is_nullish())
                .map(|v| v.to_js_string())
                .filter(|s| !s.is_empty());
            shared
                .borrow_mut()
                .wayland_protocol
                .push(WaylandProtocolAction::IdleInhibit {
                    object: object.0,
                    surface: window.map(|w| w.0),
                    active,
                    reason,
                });
        }
    }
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

fn recompute_idle_monitor(
    engine: &mut Engine,
    object: ObjectId,
    shared: &SharedState,
    reg: &PlatformReg,
) -> bool {
    let enabled = bool_prop(engine, object, "enabled");
    let timeout = get_f64(engine, object, "timeout").unwrap_or(0.0);
    let timeout_ms = timeout.max(0.0).round() as u64;
    let desired = (timeout_ms, enabled);
    let previous = reg.borrow().monitor_emitted.get(&object).copied();
    if previous != Some(desired) && (enabled || timeout_ms > 0 || previous.is_some()) {
        reg.borrow_mut().monitor_emitted.insert(object, desired);
        if !shared.borrow().wayland_protocol.syncing {
            shared
                .borrow_mut()
                .wayland_protocol
                .push(WaylandProtocolAction::IdleMonitor {
                    object: object.0,
                    timeout_ms,
                    enabled,
                });
        }
    }
    let respect = engine
        .get_property(object, "respectInhibitors")
        .ok()
        .map(|v| v.is_truthy())
        .unwrap_or(true);
    let forced = engine
        .get_property(object, "__kani_forced_idle")
        .ok()
        .and_then(|value| match value {
            QmlValue::Bool(value) => Some(value),
            _ => None,
        });
    let idle = if !enabled || timeout <= 0.0 {
        false
    } else if let Some(forced) = forced {
        forced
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

fn recompute_shortcut_inhibitor(
    engine: &mut Engine,
    object: ObjectId,
    shared: &SharedState,
    reg: &PlatformReg,
) -> bool {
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
    let base = enabled && window.is_some() && visible;
    let forced = engine
        .get_property(object, "__kani_forced_active")
        .ok()
        .and_then(|value| match value {
            QmlValue::Bool(value) => Some(value),
            _ => None,
        });
    let active = forced.map(|forced| forced && base).unwrap_or(base);
    let previous_prop = bool_prop(engine, object, "active");
    let changed = set_if_changed(engine, object, "active", QmlValue::Bool(active));
    if changed {
        let _ = engine.emit_signal(object, "activeChanged", Vec::new());
        if previous_prop && !active {
            let _ = engine.emit_signal(object, "cancelled", Vec::new());
        }
    }
    let previous = reg.borrow().shortcut_active.get(&object).copied();
    if previous != Some(active) && (active || previous == Some(true)) {
        reg.borrow_mut().shortcut_active.insert(object, active);
        if !shared.borrow().wayland_protocol.syncing {
            shared
                .borrow_mut()
                .wayland_protocol
                .push(WaylandProtocolAction::ShortcutInhibit {
                    object: object.0,
                    surface: window.map(|w| w.0),
                    active,
                });
        }
    }
    active
}

fn text_prop(engine: &Engine, object: ObjectId, name: &str) -> String {
    engine
        .get_property(object, name)
        .ok()
        .map(|v| v.to_js_string())
        .unwrap_or_default()
}

fn source_name(engine: &Engine, source: &QmlValue) -> Option<String> {
    match source {
        QmlValue::Map(map) => map
            .get("name")
            .map(QmlValue::to_js_string)
            .filter(|name| !name.is_empty()),
        QmlValue::Object(id) => engine
            .get_property(*id, "name")
            .ok()
            .map(|v| v.to_js_string())
            .filter(|name| !name.is_empty()),
        QmlValue::String(text) => (!text.is_empty()).then(|| text.clone()),
        _ => None,
    }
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

// ===========================================================================
// Live window-manager providers (Hyprland / Sway/i3) feeding the QML models
// ===========================================================================

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum WmKind {
    None,
    Hyprland,
    I3,
}

impl Default for WmKind {
    fn default() -> Self {
        Self::None
    }
}

impl WmKind {
    fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Hyprland => "hyprland",
            Self::I3 => "i3",
        }
    }
}

#[derive(Clone, Default, Debug)]
struct WmEnv {
    hypr_sig: Option<String>,
    runtime_dir: Option<String>,
    i3_sock: Option<String>,
}

#[derive(Clone, Debug)]
struct WmScreen {
    name: String,
    description: String,
    width: u32,
    height: u32,
    scale: f32,
    x: i32,
    y: i32,
    primary: bool,
    raw: serde_json::Value,
}

#[derive(Clone, Debug)]
struct WmWindowset {
    id: String,
    name: String,
    coordinates: Vec<i32>,
    active: bool,
    projection: Option<String>,
    should_display: bool,
    urgent: bool,
    can_activate: bool,
    can_deactivate: bool,
    can_remove: bool,
    can_set_projection: bool,
    raw: serde_json::Value,
}

impl WmWindowset {
    fn new(id: impl Into<String>, name: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            coordinates: Vec::new(),
            active: false,
            projection: None,
            should_display: true,
            urgent: false,
            can_activate: true,
            can_deactivate: false,
            can_remove: false,
            can_set_projection: true,
            raw: serde_json::Value::Null,
        }
    }
}

#[derive(Clone, Debug)]
struct WmToplevel {
    id: String,
    title: String,
    app_id: String,
    pid: Option<i32>,
    workspace: Option<String>,
    screen: Option<String>,
    x: i32,
    y: i32,
    width: u32,
    height: u32,
    floating: bool,
    fullscreen: bool,
    focused: bool,
    urgent: bool,
    mapped: bool,
    raw: serde_json::Value,
}

impl WmToplevel {
    fn new(id: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            app_id: String::new(),
            pid: None,
            workspace: None,
            screen: None,
            x: 0,
            y: 0,
            width: 0,
            height: 0,
            floating: false,
            fullscreen: false,
            focused: false,
            urgent: false,
            mapped: true,
            raw: serde_json::Value::Null,
        }
    }
}

#[derive(Clone, Debug)]
struct WmProjection {
    id: String,
    screens: Vec<String>,
    windowsets: Vec<String>,
}

#[derive(Clone, Debug, Default)]
struct WmFocus {
    focused_screen: Option<String>,
    focused_workspace: Option<String>,
    focused_window: Option<String>,
}

#[derive(Clone, Debug)]
struct WmSnapshot {
    kind: WmKind,
    screens: Vec<WmScreen>,
    windowsets: Vec<WmWindowset>,
    projections: Vec<WmProjection>,
    windows: Vec<WmToplevel>,
    focus: WmFocus,
}

impl Default for WmSnapshot {
    fn default() -> Self {
        Self {
            kind: WmKind::None,
            screens: Vec::new(),
            windowsets: Vec::new(),
            projections: Vec::new(),
            windows: Vec::new(),
            focus: WmFocus::default(),
        }
    }
}

impl WmSnapshot {
    fn normalize(&mut self) {
        self.screens.sort_by(|a, b| a.name.cmp(&b.name));
        self.windowsets.sort_by(|a, b| {
            (a.coordinates.as_slice(), a.id.as_str())
                .cmp(&(b.coordinates.as_slice(), b.id.as_str()))
        });
        self.windows.sort_by(|a, b| a.id.cmp(&b.id));
        for projection in &mut self.projections {
            projection.windowsets.clear();
        }
        for ws in &self.windowsets {
            if let Some(pid) = &ws.projection {
                if let Some(p) = self.projections.iter_mut().find(|p| &p.id == pid) {
                    p.windowsets.push(ws.id.clone());
                }
            }
        }
        self.projections.sort_by(|a, b| a.id.cmp(&b.id));
        if self.focus.focused_screen.is_none() {
            if let Some(ws_id) = &self.focus.focused_workspace {
                if let Some(ws) = self.windowsets.iter().find(|ws| &ws.id == ws_id) {
                    if let Some(pid) = &ws.projection {
                        if let Some(p) = self.projections.iter().find(|p| &p.id == pid) {
                            self.focus.focused_screen = p.screens.first().cloned();
                        }
                    }
                }
            }
        }
        for window in &mut self.windows {
            if window.screen.is_none() {
                if let Some(ws_id) = &window.workspace {
                    if let Some(ws) = self.windowsets.iter().find(|ws| &ws.id == ws_id) {
                        if let Some(pid) = &ws.projection {
                            if let Some(p) = self.projections.iter().find(|p| &p.id == pid) {
                                window.screen = p.screens.first().cloned();
                            }
                        }
                    }
                }
            }
        }
    }
}

#[derive(Clone, Debug)]
enum WmMessage {
    Snapshot(WmSnapshot),
    Event {
        kind: WmKind,
        name: String,
        data: String,
        payload_json: Option<String>,
    },
    State {
        kind: WmKind,
        connected: bool,
        error: Option<String>,
    },
}

#[derive(Clone, Debug)]
enum WmAction {
    ActivateWorkspace(String),
    DeactivateWorkspace(String),
    RemoveWorkspace(String),
    SetProjection { workspace: String, projection: String },
    CreateWorkspace { name: String, projection: Option<String> },
    RenameWorkspace { workspace: String, name: String },
    HyprRaw(String),
    I3Raw(String),
    ActivateToplevel(String),
    CloseToplevel(String),
}

struct PendingWmCommand {
    action: WmAction,
    reply: Sender<bool>,
}

struct WmRuntime {
    kind: WmKind,
    env: WmEnv,
    inbox: Arc<Mutex<Vec<WmMessage>>>,
    refresh: Arc<AtomicBool>,
    commands: Arc<Mutex<Vec<PendingWmCommand>>>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
    snapshot: WmSnapshot,
    connected: bool,
    hypr_monitors: HashMap<String, ObjectId>,
    hypr_workspaces: HashMap<String, ObjectId>,
    hypr_toplevels: HashMap<String, ObjectId>,
    hypr_focused_ws: Option<ObjectId>,
    hypr_focused_mon: Option<ObjectId>,
    hypr_active_window: Option<ObjectId>,
    i3_monitors: HashMap<String, ObjectId>,
    i3_workspaces: HashMap<String, ObjectId>,
    i3_focused_ws: Option<ObjectId>,
    i3_focused_mon: Option<ObjectId>,
    i3_connected: bool,
    wm_windowsets: HashMap<String, ObjectId>,
    wm_projections: HashMap<String, ObjectId>,
    toplevel_objs: HashMap<String, ObjectId>,
    tm_active: Option<ObjectId>,
    hypr_event_obj: Option<ObjectId>,
    i3_event_obj: Option<ObjectId>,
}

impl Default for WmRuntime {
    fn default() -> Self {
        Self {
            kind: WmKind::None,
            env: WmEnv::default(),
            inbox: Arc::new(Mutex::new(Vec::new())),
            refresh: Arc::new(AtomicBool::new(false)),
            commands: Arc::new(Mutex::new(Vec::new())),
            stop: Arc::new(AtomicBool::new(false)),
            handle: None,
            snapshot: WmSnapshot::default(),
            connected: false,
            hypr_monitors: HashMap::new(),
            hypr_workspaces: HashMap::new(),
            hypr_toplevels: HashMap::new(),
            hypr_focused_ws: None,
            hypr_focused_mon: None,
            hypr_active_window: None,
            i3_monitors: HashMap::new(),
            i3_workspaces: HashMap::new(),
            i3_focused_ws: None,
            i3_focused_mon: None,
            i3_connected: false,
            wm_windowsets: HashMap::new(),
            wm_projections: HashMap::new(),
            toplevel_objs: HashMap::new(),
            tm_active: None,
            hypr_event_obj: None,
            i3_event_obj: None,
        }
    }
}

impl Drop for WmRuntime {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl WmRuntime {
    fn new(shared: &SharedState) -> Self {
        let env = {
            let state = shared.borrow();
            WmEnv {
                hypr_sig: state
                    .env("HYPRLAND_INSTANCE_SIGNATURE")
                    .filter(|v| !v.trim().is_empty()),
                runtime_dir: state
                    .env("XDG_RUNTIME_DIR")
                    .filter(|v| !v.trim().is_empty()),
                i3_sock: state
                    .env("I3SOCK")
                    .filter(|v| !v.trim().is_empty())
                    .or_else(|| state.env("SWAYSOCK").filter(|v| !v.trim().is_empty())),
            }
        };
        let override_none = shared
            .borrow()
            .env("KANI_WM_PROVIDER")
            .is_some_and(|v| {
                matches!(
                    v.trim().to_ascii_lowercase().as_str(),
                    "none" | "off" | "disabled" | "0" | "static"
                )
            });
        let kind = if override_none {
            WmKind::None
        } else if env.hypr_sig.is_some() {
            WmKind::Hyprland
        } else if env.i3_sock.is_some() {
            WmKind::I3
        } else {
            WmKind::None
        };
        let inbox = Arc::new(Mutex::new(Vec::new()));
        let refresh = Arc::new(AtomicBool::new(false));
        let commands = Arc::new(Mutex::new(Vec::new()));
        let stop = Arc::new(AtomicBool::new(false));
        let handle = if kind == WmKind::None {
            None
        } else {
            Some(spawn_wm_worker(
                kind,
                env.clone(),
                inbox.clone(),
                refresh.clone(),
                commands.clone(),
                stop.clone(),
            ))
        };
        let mut snapshot = WmSnapshot::default();
        snapshot.kind = kind;
        Self {
            kind,
            env,
            inbox,
            refresh,
            commands,
            stop,
            handle,
            snapshot,
            connected: false,
            hypr_monitors: HashMap::new(),
            hypr_workspaces: HashMap::new(),
            hypr_toplevels: HashMap::new(),
            hypr_focused_ws: None,
            hypr_focused_mon: None,
            hypr_active_window: None,
            i3_monitors: HashMap::new(),
            i3_workspaces: HashMap::new(),
            i3_focused_ws: None,
            i3_focused_mon: None,
            i3_connected: false,
            wm_windowsets: HashMap::new(),
            wm_projections: HashMap::new(),
            toplevel_objs: HashMap::new(),
            tm_active: None,
            hypr_event_obj: None,
            i3_event_obj: None,
        }
    }
}

fn request_wm_refresh(reg: &PlatformReg) {
    let refresh = reg.borrow().wm.refresh.clone();
    refresh.store(true, Ordering::SeqCst);
}

fn send_wm_action(reg: &PlatformReg, action: WmAction) -> bool {
    let (kind, commands) = {
        let guard = reg.borrow();
        (guard.wm.kind, guard.wm.commands.clone())
    };
    if kind == WmKind::None {
        return false;
    }
    let (tx, rx) = mpsc::channel();
    commands.lock().unwrap().push(PendingWmCommand { action, reply: tx });
    rx.recv_timeout(Duration::from_millis(900)).unwrap_or(false)
}

fn hyprland_dispatch(reg: &PlatformReg, engine: &Engine, args: &[QmlValue]) -> bool {
    let join = |args: &[QmlValue]| {
        args.iter()
            .map(QmlValue::to_js_string)
            .collect::<Vec<_>>()
            .join(" ")
    };
    let text = if let Some(QmlValue::Array(items)) = args.first() {
        join(items)
    } else {
        join(args)
    };
    let text = text.trim().to_string();
    if text.is_empty() {
        return false;
    }
    let command = if text.starts_with("dispatch ") || text.starts_with("j/") {
        text
    } else {
        format!("dispatch {text}")
    };
    let kind = reg.borrow().wm.kind;
    if kind == WmKind::None {
        return true;
    }
    let ok = send_wm_action(reg, WmAction::HyprRaw(command));
    let _ = engine;
    ok
}

fn i3_dispatch(reg: &PlatformReg, engine: &Engine, args: &[QmlValue]) -> bool {
    let join = |args: &[QmlValue]| {
        args.iter()
            .map(QmlValue::to_js_string)
            .collect::<Vec<_>>()
            .join(" ")
    };
    let text = if let Some(QmlValue::Array(items)) = args.first() {
        join(items)
    } else {
        join(args)
    };
    let text = text.trim().to_string();
    if text.is_empty() {
        return false;
    }
    let kind = reg.borrow().wm.kind;
    if kind == WmKind::None {
        return true;
    }
    let ok = send_wm_action(reg, WmAction::I3Raw(text));
    let _ = engine;
    ok
}

fn spawn_wm_worker(
    kind: WmKind,
    env: WmEnv,
    inbox: Arc<Mutex<Vec<WmMessage>>>,
    refresh: Arc<AtomicBool>,
    commands: Arc<Mutex<Vec<PendingWmCommand>>>,
    stop: Arc<AtomicBool>,
) -> JoinHandle<()> {
    std::thread::Builder::new()
        .name("kani-wm-ipc".into())
        .spawn(move || match kind {
            WmKind::Hyprland => hyprland_worker(env, inbox, refresh, commands, stop),
            WmKind::I3 => i3_worker(env, inbox, refresh, commands, stop),
            WmKind::None => {}
        })
        .expect("spawn wm ipc thread")
}

fn push_wm_msg(inbox: &Arc<Mutex<Vec<WmMessage>>>, message: WmMessage) {
    if let Ok(mut guard) = inbox.lock() {
        let overflow = guard.len().saturating_sub(256);
        if guard.len() > 512 {
            guard.drain(..overflow);
        }
        guard.push(message);
    }
}

fn sleep_stop(stop: &AtomicBool, ms: u64) {
    let mut remaining = ms;
    while remaining > 0 && !stop.load(Ordering::SeqCst) {
        let step = remaining.min(20);
        std::thread::sleep(Duration::from_millis(step));
        remaining -= step;
    }
}

fn jstr(value: &serde_json::Value, key: &str) -> String {
    value
        .get(key)
        .and_then(serde_json::Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn jstr_opt(value: &serde_json::Value, key: &str) -> Option<String> {
    value
        .get(key)
        .and_then(serde_json::Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn jnum(value: &serde_json::Value, key: &str) -> Option<i64> {
    value.get(key).and_then(|v| {
        v.as_i64()
            .or_else(|| v.as_f64().map(|f| f as i64))
            .or_else(|| v.as_str().and_then(|s| s.parse::<i64>().ok()))
    })
}

fn jnum_f(value: &serde_json::Value, key: &str) -> Option<f64> {
    value.get(key).and_then(|v| {
        v.as_f64()
            .or_else(|| v.as_i64().map(|n| n as f64))
            .or_else(|| v.as_str().and_then(|s| s.parse::<f64>().ok()))
    })
}

fn jbool(value: &serde_json::Value, key: &str) -> Option<bool> {
    value.get(key).and_then(|v| {
        v.as_bool()
            .or_else(|| v.as_i64().map(|n| n != 0))
            .or_else(|| v.as_str().map(|s| matches!(s, "true" | "1" | "on")))
    })
}

fn jarray(value: &serde_json::Value, key: &str) -> Vec<serde_json::Value> {
    value
        .get(key)
        .and_then(serde_json::Value::as_array)
        .cloned()
        .unwrap_or_default()
}

fn hypr_paths(env: &WmEnv) -> Option<(PathBuf, PathBuf)> {
    let sig = env.hypr_sig.as_ref()?;
    let mut bases = Vec::new();
    if let Some(runtime) = &env.runtime_dir {
        bases.push(PathBuf::from(runtime).join("hypr").join(sig));
    }
    let tmp = PathBuf::from("/tmp/hypr").join(sig);
    if !bases.iter().any(|b| b == &tmp) {
        bases.push(tmp);
    }
    let mut first = None;
    for base in bases {
        let req = base.join(".socket.sock");
        let ev = base.join(".socket2.sock");
        let pair = (req.clone(), ev);
        if pair.0.exists() || pair.1.exists() {
            return Some(pair);
        }
        if first.is_none() {
            first = Some(pair);
        }
    }
    first
}

fn hypr_request(path: &PathBuf, command: &str) -> Result<String, std::io::Error> {
    let mut stream = UnixStream::connect(path)?;
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    stream.set_write_timeout(Some(Duration::from_secs(2)))?;
    stream.write_all(command.as_bytes())?;
    stream.flush()?;
    let _ = stream.shutdown(Shutdown::Write);
    let mut response = String::new();
    stream.read_to_string(&mut response)?;
    Ok(response)
}

fn hypr_fetch_snapshot(paths: &(PathBuf, PathBuf)) -> Result<WmSnapshot, String> {
    let monitors_text = hypr_request(&paths.0, "j/monitors").map_err(|e| e.to_string())?;
    let workspaces_text = hypr_request(&paths.0, "j/workspaces").map_err(|e| e.to_string())?;
    let clients_text = hypr_request(&paths.0, "j/clients").map_err(|e| e.to_string())?;
    let active_text = hypr_request(&paths.0, "j/activewindow").unwrap_or_default();
    let monitors: serde_json::Value = serde_json::from_str(&monitors_text).map_err(|e| e.to_string())?;
    let workspaces: serde_json::Value = serde_json::from_str(&workspaces_text).map_err(|e| e.to_string())?;
    let clients: serde_json::Value = serde_json::from_str(&clients_text).map_err(|e| e.to_string())?;
    let active_value: serde_json::Value = if active_text.trim().is_empty() {
        serde_json::Value::Null
    } else {
        serde_json::from_str(&active_text).unwrap_or(serde_json::Value::Null)
    };
    Ok(hypr_snapshot_from_values(&monitors, &workspaces, &clients, &active_value))
}

fn hypr_workspace_key(id: i64, name: &str) -> String {
    if name.is_empty() {
        id.to_string()
    } else {
        name.to_string()
    }
}

fn hypr_snapshot_from_values(
    monitors: &serde_json::Value,
    workspaces: &serde_json::Value,
    clients: &serde_json::Value,
    active: &serde_json::Value,
) -> WmSnapshot {
    let mut snapshot = WmSnapshot::default();
    snapshot.kind = WmKind::Hyprland;
    let monitor_values = monitors.as_array().cloned().unwrap_or_default();
    let mut monitor_by_id: HashMap<i64, String> = HashMap::new();
    let mut focused_monitor: Option<String> = None;
    let mut focused_workspace: Option<String> = None;
    let mut active_keys: Vec<String> = Vec::new();
    for (index, monitor) in monitor_values.iter().enumerate() {
        let name = jstr(monitor, "name");
        let id = jnum(monitor, "id").unwrap_or(index as i64);
        monitor_by_id.insert(id, name.clone());
        let focused = jbool(monitor, "focused").unwrap_or(false);
        let active_ws = monitor.get("activeWorkspace").cloned().unwrap_or(serde_json::Value::Null);
        let ws_id = jnum(&active_ws, "id").unwrap_or(0);
        let ws_name = jstr(&active_ws, "name");
        let key = hypr_workspace_key(ws_id, &ws_name);
        active_keys.push(key.clone());
        if focused {
            focused_monitor = Some(name.clone());
            focused_workspace = Some(key);
        }
        snapshot.screens.push(WmScreen {
            name: name.clone(),
            description: {
                let desc = jstr(monitor, "description");
                if desc.is_empty() { name.clone() } else { desc }
            },
            width: jnum(monitor, "width").unwrap_or(0).max(0) as u32,
            height: jnum(monitor, "height").unwrap_or(0).max(0) as u32,
            scale: jnum_f(monitor, "scale").unwrap_or(1.0).max(0.01) as f32,
            x: jnum(monitor, "x").unwrap_or(0) as i32,
            y: jnum(monitor, "y").unwrap_or(0) as i32,
            primary: false,
            raw: monitor.clone(),
        });
        if !name.is_empty() {
            snapshot.projections.push(WmProjection {
                id: format!("monitor:{name}"),
                screens: vec![name],
                windowsets: Vec::new(),
            });
        }
    }
    let workspace_values = workspaces.as_array().cloned().unwrap_or_default();
    for workspace in &workspace_values {
        let id = jnum(workspace, "id").unwrap_or(0);
        let name_raw = jstr(workspace, "name");
        let key = hypr_workspace_key(id, &name_raw);
        let name = if name_raw.is_empty() { key.clone() } else { name_raw };
        let monitor = jstr(workspace, "monitor");
        let projection = if monitor.is_empty() {
            None
        } else {
            let pid = format!("monitor:{monitor}");
            if !snapshot.projections.iter().any(|p| p.id == pid) {
                snapshot.projections.push(WmProjection {
                    id: pid.clone(),
                    screens: vec![monitor.clone()],
                    windowsets: Vec::new(),
                });
            }
            Some(pid)
        };
        snapshot.windowsets.push(WmWindowset {
            id: key.clone(),
            name: name.clone(),
            coordinates: vec![id as i32],
            active: active_keys.iter().any(|k| k == &key),
            projection,
            should_display: !name.starts_with("special:"),
            urgent: jbool(workspace, "urgent").unwrap_or(false),
            can_activate: true,
            can_deactivate: false,
            can_remove: false,
            can_set_projection: true,
            raw: workspace.clone(),
        });
    }
    let active_address = active
        .get("address")
        .and_then(serde_json::Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let client_values = clients.as_array().cloned().unwrap_or_default();
    for client in &client_values {
        let address = jstr(client, "address");
        let title = jstr(client, "title");
        if address.is_empty() && title.is_empty() {
            continue;
        }
        let id = if address.is_empty() {
            format!("pid:{}", jnum(client, "pid").unwrap_or(0))
        } else {
            address.clone()
        };
        let mut workspace_id = None;
        let mut workspace_monitor = None;
        if let Some(ws) = client.get("workspace") {
            let ws_id = jnum(ws, "id").unwrap_or(0);
            let ws_name = jstr(ws, "name");
            let key = hypr_workspace_key(ws_id, &ws_name);
            if let Some(found) = snapshot.windowsets.iter().find(|w| {
                w.id == key
                    || w.id == ws_id.to_string()
                    || (!ws_name.is_empty() && w.name == ws_name)
                    || w.coordinates.first().copied() == Some(ws_id as i32)
            }) {
                workspace_id = Some(found.id.clone());
                workspace_monitor = found.projection.as_ref().and_then(|p| {
                    p.strip_prefix("monitor:").map(str::to_string)
                });
            } else {
                workspace_id = Some(key);
            }
        }
        let monitor_id = jnum(client, "monitor");
        let screen = monitor_id
            .and_then(|id| monitor_by_id.get(&id).cloned())
            .or(workspace_monitor);
        let focused = active_address
            .as_deref()
            .map(|addr| addr == id)
            .unwrap_or_else(|| jnum(client, "focusHistoryID") == Some(0));
        let at = jarray(client, "at");
        let size = jarray(client, "size");
        let get_i = |arr: &[serde_json::Value], idx: usize| -> i64 {
            arr.get(idx).and_then(|v| v.as_i64()).unwrap_or(0)
        };
        let mapped = jbool(client, "mapped").unwrap_or(true)
            && !jbool(client, "hidden").unwrap_or(false);
        snapshot.windows.push(WmToplevel {
            id,
            title,
            app_id: {
                let class = jstr(client, "class");
                if class.is_empty() { jstr(client, "initialClass") } else { class }
            },
            pid: jnum(client, "pid").map(|v| v as i32),
            workspace: workspace_id,
            screen,
            x: get_i(&at, 0) as i32,
            y: get_i(&at, 1) as i32,
            width: get_i(&size, 0).max(0) as u32,
            height: get_i(&size, 1).max(0) as u32,
            floating: jbool(client, "floating").unwrap_or(false),
            fullscreen: jnum(client, "fullscreen").unwrap_or(0) != 0,
            focused,
            urgent: false,
            mapped,
            raw: client.clone(),
        });
    }
    let focused_window = active_address.or_else(|| {
        snapshot
            .windows
            .iter()
            .find(|w| w.focused)
            .map(|w| w.id.clone())
    });
    snapshot.focus = WmFocus {
        focused_screen: focused_monitor,
        focused_workspace,
        focused_window,
    };
    snapshot.normalize();
    snapshot
}

fn find_ws_index(snapshot: &WmSnapshot, key: &str) -> Option<usize> {
    snapshot
        .windowsets
        .iter()
        .position(|ws| ws.id == key || ws.name == key)
}

fn apply_hypr_event(snapshot: &mut WmSnapshot, name: &str, data: &str) -> bool {
    let mut need_snapshot = false;
    match name {
        "workspace" => {
            if let Some(index) = find_ws_index(snapshot, data) {
                let target_id = snapshot.windowsets[index].id.clone();
                let target_proj = snapshot.windowsets[index].projection.clone();
                for (i, ws) in snapshot.windowsets.iter_mut().enumerate() {
                    if i != index && ws.active && ws.projection == target_proj {
                        ws.active = false;
                    }
                }
                snapshot.windowsets[index].active = true;
                snapshot.focus.focused_workspace = Some(target_id);
                if let Some(pid) = target_proj.as_deref() {
                    if let Some(screen) = snapshot
                        .projections
                        .iter()
                        .find(|p| p.id == pid)
                        .and_then(|p| p.screens.first())
                        .cloned()
                    {
                        snapshot.focus.focused_screen = Some(screen);
                    }
                }
                snapshot.normalize();
            } else {
                need_snapshot = true;
            }
        }
        "workspacev2" => {
            if let Some((_, ws_name)) = data.split_once(',') {
                let id = data.split_once(',').map(|(a, _)| a).unwrap_or("");
                let key = hypr_workspace_key(id.parse().unwrap_or(0), ws_name);
                if let Some(index) = find_ws_index(snapshot, &key) {
                    let target_id = snapshot.windowsets[index].id.clone();
                    let target_proj = snapshot.windowsets[index].projection.clone();
                    for (i, ws) in snapshot.windowsets.iter_mut().enumerate() {
                        if i != index && ws.active && ws.projection == target_proj {
                            ws.active = false;
                        }
                    }
                    snapshot.windowsets[index].active = true;
                    snapshot.focus.focused_workspace = Some(target_id);
                    snapshot.normalize();
                } else {
                    need_snapshot = true;
                }
            } else {
                need_snapshot = true;
            }
        }
        "focusedmon" => {
            if let Some((monitor, workspace)) = data.split_once(',') {
                if let Some(index) = find_ws_index(snapshot, workspace) {
                    let ws_id = snapshot.windowsets[index].id.clone();
                    let mut actives = Vec::new();
                    for ws in snapshot.windowsets.iter_mut() {
                        let on_monitor = ws
                            .projection
                            .as_deref()
                            .is_some_and(|p| p == format!("monitor:{monitor}"));
                        if on_monitor {
                            ws.active = ws.id == ws_id;
                            actives.push(ws.id.clone());
                        }
                    }
                    snapshot.focus.focused_screen = Some(monitor.to_string());
                    snapshot.focus.focused_workspace = Some(ws_id);
                    snapshot.normalize();
                } else {
                    need_snapshot = true;
                }
            } else {
                need_snapshot = true;
            }
        }
        "activewindow" => {
            let (class, title) = data.split_once(',').unwrap_or((data, ""));
            let found = snapshot
                .windows
                .iter()
                .find(|w| w.app_id == class && (title.is_empty() || w.title == title))
                .or_else(|| snapshot.windows.iter().find(|w| w.title == title && !title.is_empty()))
                .map(|w| w.id.clone());
            if let Some(id) = found {
                for w in snapshot.windows.iter_mut() {
                    w.focused = w.id == id;
                }
                snapshot.focus.focused_window = Some(id);
            } else {
                need_snapshot = true;
            }
        }
        "activewindowv2" => {
            let target = if data.trim().is_empty() {
                None
            } else {
                Some(data.trim().to_string())
            };
            match &target {
                Some(id) if snapshot.windows.iter().any(|w| &w.id == id) => {
                    for w in snapshot.windows.iter_mut() {
                        w.focused = Some(&w.id) == target.as_ref();
                    }
                    snapshot.focus.focused_window = target;
                }
                None => {
                    for w in snapshot.windows.iter_mut() {
                        w.focused = false;
                    }
                    snapshot.focus.focused_window = None;
                }
                _ => need_snapshot = true,
            }
        }
        "openwindow" => {
            let mut fields = data.splitn(4, ',');
            let address = fields.next().unwrap_or_default();
            let workspace = fields.next().unwrap_or_default();
            let class = fields.next().unwrap_or_default();
            let title = fields.next().unwrap_or_default();
            if let Some(index) = find_ws_index(snapshot, workspace) {
                let ws_id = snapshot.windowsets[index].id.clone();
                let screen = snapshot.windowsets[index].projection.as_ref().and_then(|p| {
                    snapshot
                        .projections
                        .iter()
                        .find(|proj| &proj.id == p)
                        .and_then(|proj| proj.screens.first())
                        .cloned()
                });
                if let Some(existing) = snapshot.windows.iter_mut().find(|w| w.id == address) {
                    existing.title = title.to_string();
                    existing.app_id = class.to_string();
                    existing.workspace = Some(ws_id);
                    if existing.screen.is_none() {
                        existing.screen = screen;
                    }
                } else {
                    let mut window = WmToplevel::new(address, title);
                    window.app_id = class.to_string();
                    window.workspace = Some(ws_id);
                    window.screen = screen;
                    snapshot.windows.push(window);
                }
                snapshot.normalize();
            } else {
                need_snapshot = true;
            }
        }
        "closewindow" => {
            snapshot.windows.retain(|w| w.id != data);
            if snapshot.focus.focused_window.as_deref() == Some(data) {
                snapshot.focus.focused_window = None;
            }
        }
        "movewindow" => {
            if let Some((address, workspace)) = data.split_once(',') {
                if let Some(index) = find_ws_index(snapshot, workspace) {
                    let ws_id = snapshot.windowsets[index].id.clone();
                    let screen = snapshot.windowsets[index].projection.as_ref().and_then(|p| {
                        snapshot
                            .projections
                            .iter()
                            .find(|proj| &proj.id == p)
                            .and_then(|proj| proj.screens.first())
                            .cloned()
                    });
                    if let Some(window) = snapshot.windows.iter_mut().find(|w| w.id == address) {
                        window.workspace = Some(ws_id);
                        window.screen = screen;
                    } else {
                        need_snapshot = true;
                    }
                } else {
                    need_snapshot = true;
                }
            }
        }
        "movewindowv2" => {
            let mut fields = data.splitn(3, ',');
            let _id = fields.next();
            let address = fields.next().unwrap_or_default();
            let workspace = fields.next().unwrap_or_default();
            if let Some(index) = find_ws_index(snapshot, workspace) {
                let ws_id = snapshot.windowsets[index].id.clone();
                let screen = snapshot.windowsets[index].projection.as_ref().and_then(|p| {
                    snapshot
                        .projections
                        .iter()
                        .find(|proj| &proj.id == p)
                        .and_then(|proj| proj.screens.first())
                        .cloned()
                });
                if let Some(window) = snapshot.windows.iter_mut().find(|w| w.id == address) {
                    window.workspace = Some(ws_id);
                    window.screen = screen;
                }
            } else {
                need_snapshot = true;
            }
        }
        "createworkspace" => {
            if find_ws_index(snapshot, data).is_none() {
                let coord = data.parse::<i32>().unwrap_or(0);
                let ws = WmWindowset::new(data, data);
                let mut ws = ws;
                ws.coordinates = vec![coord];
                snapshot.windowsets.push(ws);
                snapshot.normalize();
            }
        }
        "createworkspacev2" => {
            if let Some((id, ws_name)) = data.split_once(',') {
                let key = hypr_workspace_key(id.parse().unwrap_or(0), ws_name);
                if find_ws_index(snapshot, &key).is_none() {
                    let mut ws = WmWindowset::new(key.clone(), ws_name);
                    ws.coordinates = vec![id.parse().unwrap_or(0)];
                    snapshot.windowsets.push(ws);
                    snapshot.normalize();
                }
            }
        }
        "destroyworkspace" => {
            snapshot.windowsets.retain(|w| w.id != data && w.name != data);
            snapshot.normalize();
        }
        "destroyworkspacev2" => {
            if let Some((id, ws_name)) = data.split_once(',') {
                let key = hypr_workspace_key(id.parse().unwrap_or(0), ws_name);
                snapshot.windowsets.retain(|w| w.id != key && w.name != ws_name);
                snapshot.normalize();
            }
        }
        "renameworkspace" => {
            if let Some((id, new_name)) = data.split_once(',') {
                let old_key = id.to_string();
                let coord = id.parse::<i32>().ok();
                if let Some(index) = snapshot
                    .windowsets
                    .iter()
                    .position(|w| w.id == old_key || Some(w.coordinates.first().copied().unwrap_or(0)) == coord)
                {
                    let old_id = snapshot.windowsets[index].id.clone();
                    snapshot.windowsets[index].id = new_name.to_string();
                    snapshot.windowsets[index].name = new_name.to_string();
                    for window in snapshot.windows.iter_mut() {
                        if window.workspace.as_deref() == Some(old_id.as_str()) {
                            window.workspace = Some(new_name.to_string());
                        }
                    }
                    if snapshot.focus.focused_workspace.as_deref() == Some(old_id.as_str()) {
                        snapshot.focus.focused_workspace = Some(new_name.to_string());
                    }
                    snapshot.normalize();
                } else {
                    need_snapshot = true;
                }
            }
        }
        "urgent" => {
            if let Some(window) = snapshot.windows.iter_mut().find(|w| w.id == data) {
                window.urgent = true;
                if let Some(ws_id) = window.workspace.clone() {
                    if let Some(ws) = snapshot.windowsets.iter_mut().find(|w| w.id == ws_id) {
                        ws.urgent = true;
                    }
                }
            } else {
                need_snapshot = true;
            }
        }
        "windowtitle" => {
            if let Some(focused) = snapshot.focus.focused_window.clone() {
                if let Some(window) = snapshot.windows.iter_mut().find(|w| w.id == focused) {
                    window.title = data.to_string();
                }
            }
        }
        "windowtitlev2" => {
            if let Some((address, title)) = data.split_once(',') {
                if let Some(window) = snapshot.windows.iter_mut().find(|w| w.id == address) {
                    window.title = title.to_string();
                } else {
                    need_snapshot = true;
                }
            }
        }
        "fullscreen" => {
            let state = matches!(data.trim(), "1" | "true" | "on");
            if let Some(focused) = snapshot.focus.focused_window.clone() {
                if let Some(window) = snapshot.windows.iter_mut().find(|w| w.id == focused) {
                    window.fullscreen = state;
                }
            }
        }
        "changefloatingmode" => {
            if let Some((address, state)) = data.split_once(',') {
                if let Some(window) = snapshot.windows.iter_mut().find(|w| w.id == address) {
                    window.floating = matches!(state.trim(), "1" | "true" | "on");
                } else {
                    need_snapshot = true;
                }
            }
        }
        "monitoradded"
        | "monitoraddedv2"
        | "monitorremoved"
        | "monitorremovedv2"
        | "activespecial" => need_snapshot = true,
        _ => {}
    }
    need_snapshot
}

fn hyprland_worker(
    env: WmEnv,
    inbox: Arc<Mutex<Vec<WmMessage>>>,
    refresh: Arc<AtomicBool>,
    commands: Arc<Mutex<Vec<PendingWmCommand>>>,
    stop: Arc<AtomicBool>,
) {
    let mut backoff = 50u64;
    while !stop.load(Ordering::SeqCst) {
        let Some(paths) = hypr_paths(&env) else {
            push_wm_msg(
                &inbox,
                WmMessage::State {
                    kind: WmKind::Hyprland,
                    connected: false,
                    error: Some("Hyprland socket paths unavailable".into()),
                },
            );
            sleep_stop(&stop, backoff);
            backoff = (backoff * 2).min(1000);
            continue;
        };
        let mut event_stream = match UnixStream::connect(&paths.1) {
            Ok(stream) => stream,
            Err(err) => {
                push_wm_msg(
                    &inbox,
                    WmMessage::State {
                        kind: WmKind::Hyprland,
                        connected: false,
                        error: Some(err.to_string()),
                    },
                );
                sleep_stop(&stop, backoff);
                backoff = (backoff * 2).min(1000);
                continue;
            }
        };
        let _ = event_stream.set_read_timeout(Some(Duration::from_millis(20)));
        push_wm_msg(
            &inbox,
            WmMessage::State {
                kind: WmKind::Hyprland,
                connected: true,
                error: None,
            },
        );
        backoff = 50;
        let mut state = WmSnapshot::default();
        state.kind = WmKind::Hyprland;
        let mut have_snapshot = false;
        let mut line_buf: Vec<u8> = Vec::new();
        loop {
            if stop.load(Ordering::SeqCst) {
                break;
            }
            if refresh.swap(false, Ordering::SeqCst) || !have_snapshot {
                match hypr_fetch_snapshot(&paths) {
                    Ok(snapshot) => {
                        state = snapshot;
                        have_snapshot = true;
                        push_wm_msg(&inbox, WmMessage::Snapshot(state.clone()));
                    }
                    Err(err) => {
                        push_wm_msg(
                            &inbox,
                            WmMessage::State {
                                kind: WmKind::Hyprland,
                                connected: false,
                                error: Some(err),
                            },
                        );
                        break;
                    }
                }
            }
            let pending: Vec<PendingWmCommand> = {
                let mut guard = commands.lock().unwrap();
                guard.drain(..).collect()
            };
            for item in pending {
                let ok = execute_hypr_action(&paths, &item.action);
                let _ = item.reply.send(ok);
            }
            let mut chunk = [0u8; 4096];
            match event_stream.read(&mut chunk) {
                Ok(0) => {
                    push_wm_msg(
                        &inbox,
                        WmMessage::State {
                            kind: WmKind::Hyprland,
                            connected: false,
                            error: Some("Hyprland event socket closed".into()),
                        },
                    );
                    break;
                }
                Ok(n) => {
                    line_buf.extend_from_slice(&chunk[..n]);
                    let mut lines = Vec::new();
                    while let Some(pos) = line_buf.iter().position(|b| *b == b'\n') {
                        let line: Vec<u8> = line_buf.drain(..=pos).collect();
                        lines.push(
                            String::from_utf8_lossy(&line)
                                .trim_end_matches(['\r', '\n'])
                                .to_string(),
                        );
                    }
                    for line in lines {
                        if line.trim().is_empty() {
                            continue;
                        }
                        let (name, data) = line
                            .split_once(">>")
                            .map(|(a, b)| (a.to_string(), b.to_string()))
                            .unwrap_or_else(|| (line.clone(), String::new()));
                        push_wm_msg(
                            &inbox,
                            WmMessage::Event {
                                kind: WmKind::Hyprland,
                                name: name.clone(),
                                data: data.clone(),
                                payload_json: None,
                            },
                        );
                        let need_more = apply_hypr_event(&mut state, &name, &data);
                        push_wm_msg(&inbox, WmMessage::Snapshot(state.clone()));
                        if need_more {
                            refresh.store(true, Ordering::SeqCst);
                        }
                    }
                }
                Err(err)
                    if matches!(
                        err.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) || err.kind() == std::io::ErrorKind::Interrupted => {}
                Err(err) => {
                    push_wm_msg(
                        &inbox,
                        WmMessage::State {
                            kind: WmKind::Hyprland,
                            connected: false,
                            error: Some(err.to_string()),
                        },
                    );
                    break;
                }
            }
        }
        let pending: Vec<PendingWmCommand> = {
            let mut guard = commands.lock().unwrap();
            guard.drain(..).collect()
        };
        for item in pending {
            let _ = item.reply.send(false);
        }
        sleep_stop(&stop, backoff);
    }
}

fn execute_hypr_action(paths: &(PathBuf, PathBuf), action: &WmAction) -> bool {
    let command = match action {
        WmAction::HyprRaw(cmd) => cmd.clone(),
        WmAction::I3Raw(_) => return false,
        WmAction::ActivateWorkspace(id) => format!("dispatch workspace {id}"),
        WmAction::DeactivateWorkspace(_) | WmAction::RemoveWorkspace(_) => return false,
        WmAction::SetProjection { workspace, projection } => {
            let monitor = projection
                .strip_prefix("monitor:")
                .or_else(|| projection.strip_prefix("output:"))
                .unwrap_or(projection);
            format!("dispatch moveworkspace {workspace} {monitor}")
        }
        WmAction::CreateWorkspace { name, projection } => {
            if let Some(projection) = projection {
                let monitor = projection
                    .strip_prefix("monitor:")
                    .or_else(|| projection.strip_prefix("output:"))
                    .unwrap_or(projection);
                let _ = hypr_request(&paths.1, &format!("dispatch workspace {name}"));
                format!("dispatch moveworkspace {name} {monitor}")
            } else {
                format!("dispatch workspace {name}")
            }
        }
        WmAction::RenameWorkspace { workspace, name } => {
            format!("dispatch renameworkspace {workspace} {name}")
        }
        WmAction::ActivateToplevel(id) => format!("dispatch focuswindow address:{id}"),
        WmAction::CloseToplevel(id) => format!("dispatch closewindow address:{id}"),
    };
    match hypr_request(&paths.0, &command) {
        Ok(response) => {
            let trimmed = response.trim();
            trimmed.is_empty() || trimmed.eq_ignore_ascii_case("ok")
        }
        Err(_) => false,
    }
}

const I3_MAGIC: &[u8; 6] = b"i3-ipc";
const I3_EVENT_BIT: u32 = 0x8000_0000;

fn i3_encode(kind: u32, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(14 + payload.len());
    out.extend_from_slice(I3_MAGIC);
    out.extend_from_slice(&(payload.len() as u32).to_ne_bytes());
    out.extend_from_slice(&kind.to_ne_bytes());
    out.extend_from_slice(payload);
    out
}

fn i3_read_frame(stream: &mut UnixStream, buf: &mut Vec<u8>) -> Result<(u32, Vec<u8>), String> {
    loop {
        if buf.len() >= 14 && &buf[..6] == I3_MAGIC {
            let len = u32::from_ne_bytes([buf[6], buf[7], buf[8], buf[9]]) as usize;
            let kind = u32::from_ne_bytes([buf[10], buf[11], buf[12], buf[13]]);
            if len > 16 * 1024 * 1024 {
                return Err("i3-ipc frame too large".into());
            }
            if buf.len() >= 14 + len {
                let payload = buf[14..14 + len].to_vec();
                buf.drain(..14 + len);
                return Ok((kind, payload));
            }
        }
        let mut chunk = [0u8; 4096];
        match stream.read(&mut chunk) {
            Ok(0) => return Err("i3-ipc socket closed".into()),
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(err.to_string()),
        }
    }
}

fn i3_request(stream: &mut UnixStream, kind: u32, payload: &[u8]) -> Result<Vec<u8>, String> {
    stream
        .write_all(&i3_encode(kind, payload))
        .map_err(|e| e.to_string())?;
    stream.flush().map_err(|e| e.to_string())?;
    let mut buf = Vec::new();
    loop {
        let (reply_kind, reply) = i3_read_frame(stream, &mut buf)?;
        if reply_kind == kind {
            return Ok(reply);
        }
    }
}

fn i3_request_text(stream: &mut UnixStream, kind: u32, payload: &[u8]) -> Result<String, String> {
    let bytes = i3_request(stream, kind, payload)?;
    String::from_utf8(bytes).map_err(|e| e.to_string())
}

fn i3_workspace_from_value(value: &serde_json::Value, index: usize) -> Option<WmWindowset> {
    if value.is_null() {
        return None;
    }
    let id_num = jnum(value, "id").or_else(|| jnum(value, "num"))?;
    let name = {
        let name = jstr(value, "name");
        if name.is_empty() { id_num.to_string() } else { name }
    };
    let num = jnum(value, "num").or_else(|| jnum(value, "number")).unwrap_or(id_num) as i32;
    let output = jstr(value, "output");
    let visible = jbool(value, "visible").unwrap_or(false);
    let focused = jbool(value, "focused").unwrap_or(false);
    let urgent = jbool(value, "urgent").unwrap_or(false);
    let projection = if output.is_empty() {
        None
    } else {
        Some(format!("output:{output}"))
    };
    Some(WmWindowset {
        id: id_num.to_string(),
        name,
        coordinates: vec![if num == 0 { index as i32 } else { num }],
        active: visible || focused,
        projection,
        should_display: true,
        urgent,
        can_activate: true,
        can_deactivate: false,
        can_remove: false,
        can_set_projection: true,
        raw: value.clone(),
    })
}

struct I3TreeCtx {
    output: Option<String>,
    workspace: Option<String>,
    floating: bool,
}

fn walk_i3_tree(
    node: &serde_json::Value,
    ctx: &I3TreeCtx,
    windowsets: &[WmWindowset],
    out: &mut Vec<WmToplevel>,
) {
    let mut ctx = I3TreeCtx {
        output: ctx.output.clone(),
        workspace: ctx.workspace.clone(),
        floating: ctx.floating,
    };
    let node_type = jstr(node, "type");
    if let Some(output) = jstr_opt(node, "output") {
        ctx.output = Some(output);
    }
    if node_type == "output" {
        if let Some(name) = jstr_opt(node, "name") {
            ctx.output = Some(name);
        }
    }
    if node_type == "workspace" {
        let name = jstr_opt(node, "name");
        let id = jnum(node, "id").map(|v| v.to_string());
        let found = windowsets.iter().find(|ws| {
            id.as_deref() == Some(ws.id.as_str())
                || name.as_deref() == Some(ws.name.as_str())
        });
        if let Some(ws) = found {
            ctx.workspace = Some(ws.id.clone());
            if let Some(pid) = ws.projection.as_deref() {
                if let Some(output) = pid.strip_prefix("output:") {
                    ctx.output = Some(output.to_string());
                }
            }
        } else {
            ctx.workspace = id.or(name);
        }
    }
    if node_type == "floating_con" {
        ctx.floating = true;
    }
    let has_identity = node.get("window").is_some_and(|v| !v.is_null())
        || jstr(node, "app_id").len() > 0
        || node.get("window_properties").is_some_and(|v| !v.is_null());
    if (node_type == "con" || node_type == "floating_con") && has_identity {
        let id = jnum(node, "id")
            .map(|v| v.to_string())
            .or_else(|| jnum(node, "window").map(|w| format!("x11:{w}")))
            .unwrap_or_default();
        let props = node
            .get("window_properties")
            .cloned()
            .unwrap_or(serde_json::Value::Null);
        let title = {
            let name = jstr(node, "name");
            if name.is_empty() { jstr(&props, "title") } else { name }
        };
        let app_id = {
            let app_id = jstr(node, "app_id");
            if app_id.is_empty() { jstr(&props, "class") } else { app_id }
        };
        let rect = node
            .get("rect")
            .or_else(|| node.get("geometry"))
            .cloned()
            .unwrap_or(serde_json::Value::Null);
        out.push(WmToplevel {
            id,
            title,
            app_id,
            pid: jnum(node, "pid").map(|v| v as i32),
            workspace: ctx.workspace.clone(),
            screen: ctx.output.clone(),
            x: jnum(&rect, "x").unwrap_or(0) as i32,
            y: jnum(&rect, "y").unwrap_or(0) as i32,
            width: jnum(&rect, "width").unwrap_or(0).max(0) as u32,
            height: jnum(&rect, "height").unwrap_or(0).max(0) as u32,
            floating: ctx.floating || node_type == "floating_con",
            fullscreen: jnum(node, "fullscreen_mode").unwrap_or(0) != 0,
            focused: jbool(node, "focused").unwrap_or(false),
            urgent: jbool(node, "urgent").unwrap_or(false),
            mapped: jbool(node, "visible").unwrap_or(true),
            raw: node.clone(),
        });
    }
    for child in jarray(node, "nodes") {
        walk_i3_tree(&child, &ctx, windowsets, out);
    }
    for child in jarray(node, "floating_nodes") {
        let mut floating_ctx = I3TreeCtx {
            output: ctx.output.clone(),
            workspace: ctx.workspace.clone(),
            floating: true,
        };
        walk_i3_tree(&child, &floating_ctx, windowsets, out);
        let _ = &mut floating_ctx;
    }
}

fn i3_snapshot_from_json(
    workspaces_json: &str,
    outputs_json: &str,
    tree_json: &str,
) -> Result<WmSnapshot, String> {
    let workspaces: serde_json::Value =
        serde_json::from_str(workspaces_json).map_err(|e| e.to_string())?;
    let outputs: serde_json::Value =
        serde_json::from_str(outputs_json).map_err(|e| e.to_string())?;
    let tree: serde_json::Value = serde_json::from_str(tree_json).map_err(|e| e.to_string())?;
    let mut snapshot = WmSnapshot::default();
    snapshot.kind = WmKind::I3;
    for (index, ws) in workspaces
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .enumerate()
    {
        if let Some(ws) = i3_workspace_from_value(ws, index) {
            snapshot.windowsets.push(ws);
        }
    }
    let focused_ws = snapshot
        .windowsets
        .iter()
        .find(|ws| jbool(&ws.raw, "focused").unwrap_or(false))
        .or_else(|| snapshot.windowsets.iter().find(|ws| ws.active))
        .cloned();
    for (index, output) in outputs
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .enumerate()
    {
        let name = jstr(output, "name");
        if name.is_empty() {
            continue;
        }
        let rect = output
            .get("rect")
            .cloned()
            .unwrap_or(serde_json::Value::Null);
        snapshot.screens.push(WmScreen {
            name: name.clone(),
            description: name.clone(),
            width: jnum(&rect, "width").unwrap_or(0).max(0) as u32,
            height: jnum(&rect, "height").unwrap_or(0).max(0) as u32,
            scale: 1.0,
            x: jnum(&rect, "x").unwrap_or(0) as i32,
            y: jnum(&rect, "y").unwrap_or(0) as i32,
            primary: jbool(output, "primary").unwrap_or(index == 0),
            raw: output.clone(),
        });
        snapshot.projections.push(WmProjection {
            id: format!("output:{name}"),
            screens: vec![name],
            windowsets: Vec::new(),
        });
    }
    for ws in &snapshot.windowsets {
        if let Some(output) = ws.projection.as_deref().and_then(|p| p.strip_prefix("output:")) {
            if !snapshot
                .projections
                .iter()
                .any(|p| p.id == format!("output:{output}"))
            {
                snapshot.projections.push(WmProjection {
                    id: format!("output:{output}"),
                    screens: if output.is_empty() { Vec::new() } else { vec![output.to_string()] },
                    windowsets: Vec::new(),
                });
            }
        }
    }
    let ctx = I3TreeCtx {
        output: None,
        workspace: None,
        floating: false,
    };
    walk_i3_tree(&tree, &ctx, &snapshot.windowsets, &mut snapshot.windows);
    let focused_window = snapshot
        .windows
        .iter()
        .find(|w| w.focused)
        .map(|w| w.id.clone());
    let focus_screen = focused_ws.as_ref().and_then(|ws| {
        ws.projection
            .as_deref()
            .and_then(|p| p.strip_prefix("output:").map(str::to_string))
    });
    snapshot.focus = WmFocus {
        focused_screen: focus_screen,
        focused_workspace: focused_ws.as_ref().map(|ws| ws.id.clone()),
        focused_window,
    };
    snapshot.normalize();
    Ok(snapshot)
}

fn apply_i3_event(snapshot: &mut WmSnapshot, event_type: u32, payload: &str) {
    let kind = event_type & !I3_EVENT_BIT;
    if kind == 0 {
        let Ok(value) = serde_json::from_str::<serde_json::Value>(payload) else {
            return;
        };
        let change = jstr(&value, "change");
        let old = value
            .get("old")
            .and_then(|v| i3_workspace_from_value(v, 0));
        let current = value
            .get("current")
            .and_then(|v| i3_workspace_from_value(v, 0));
        let focused = value
            .get("current")
            .and_then(|v| v.get("focused"))
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        if change == "empty" {
            if let Some(old) = &old {
                snapshot.windowsets.retain(|ws| ws.id != old.id);
            }
            if let Some(current) = &current {
                upsert_windowset(snapshot, current.clone());
            }
        } else {
            if change == "rename" {
                if let Some(old) = &old {
                    snapshot.windowsets.retain(|ws| ws.id != old.id);
                }
            }
            if let Some(current) = &current {
                upsert_windowset(snapshot, current.clone());
            }
            if let Some(old) = &old {
                let same = current
                    .as_ref()
                    .is_some_and(|c| c.id == old.id);
                if !same && change != "rename" {
                    let mut updated = old.clone();
                    if current.as_ref().is_some_and(|c| c.active) {
                        updated.active = false;
                    }
                    upsert_windowset(snapshot, updated);
                }
            }
        }
        if focused {
            if let Some(current) = current.as_ref() {
                snapshot.focus.focused_workspace = Some(current.id.clone());
                if let Some(output) = current
                    .projection
                    .as_deref()
                    .and_then(|p| p.strip_prefix("output:"))
                {
                    snapshot.focus.focused_screen = Some(output.to_string());
                }
            }
        }
        snapshot.normalize();
    }
}

fn upsert_windowset(snapshot: &mut WmSnapshot, workspace: WmWindowset) {
    if let Some(existing) = snapshot.windowsets.iter_mut().find(|w| w.id == workspace.id) {
        *existing = workspace;
    } else {
        snapshot.windowsets.push(workspace);
    }
}

fn i3_execute_action(stream: &mut UnixStream, snapshot: &WmSnapshot, action: &WmAction) -> bool {
    let resolve_ws = |id: &str| -> String {
        snapshot
            .windowsets
            .iter()
            .find(|ws| ws.id == id || ws.name == id)
            .map(|ws| ws.name.clone())
            .unwrap_or_else(|| id.to_string())
    };
    let quote = |value: &str| -> String {
        if !value.is_empty()
            && value
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':' | '/' | '@' | '+'))
        {
            value.to_string()
        } else {
            format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""))
        }
    };
    let projection_output = |projection: &str| -> String {
        projection
            .strip_prefix("output:")
            .or_else(|| projection.strip_prefix("monitor:"))
            .unwrap_or(projection)
            .to_string()
    };
    let command = match action {
        WmAction::I3Raw(command) => command.clone(),
        WmAction::ActivateWorkspace(id) => format!("workspace {}", quote(&resolve_ws(id))),
        WmAction::DeactivateWorkspace(_) | WmAction::RemoveWorkspace(_) => return false,
        WmAction::SetProjection { workspace, projection } => format!(
            "workspace {}; move workspace to output {}",
            quote(&resolve_ws(workspace)),
            quote(&projection_output(projection))
        ),
        WmAction::CreateWorkspace { name, projection } => {
            let mut cmd = format!("workspace {}", quote(name));
            if let Some(projection) = projection {
                let output = projection_output(projection);
                if !output.is_empty() {
                    cmd.push_str(&format!("; move workspace to output {}", quote(&output)));
                }
            }
            cmd
        }
        WmAction::RenameWorkspace { workspace, name } => format!(
            "rename workspace {} to {}",
            quote(&resolve_ws(workspace)),
            quote(name)
        ),
        WmAction::ActivateToplevel(id) => format!("[con_id={id}] focus"),
        WmAction::CloseToplevel(id) => format!("[con_id={id}] kill"),
        WmAction::HyprRaw(_) => return false,
    };
    let payload = serde_json::json!([command]).to_string();
    match i3_request(stream, 0, payload.as_bytes()) {
        Ok(reply) => {
            let Ok(value) = serde_json::from_slice::<serde_json::Value>(&reply) else {
                return false;
            };
            value
                .as_array()
                .map(|entries| {
                    entries.iter().all(|entry| {
                        entry.get("success").and_then(serde_json::Value::as_bool) == Some(true)
                    })
                })
                .unwrap_or(false)
        }
        Err(_) => false,
    }
}

fn drain_i3_event_frames(
    inbox: &Arc<Mutex<Vec<WmMessage>>>,
    state: &mut WmSnapshot,
    refresh: &Arc<AtomicBool>,
    event_buf: &mut Vec<u8>,
) -> Result<(), String> {
    loop {
        if event_buf.len() < 14 || &event_buf[..6] != I3_MAGIC {
            break;
        }
        let len = u32::from_ne_bytes([event_buf[6], event_buf[7], event_buf[8], event_buf[9]])
            as usize;
        if len > 16 * 1024 * 1024 {
            return Err("i3-ipc frame too large".into());
        }
        if event_buf.len() < 14 + len {
            break;
        }
        let kind = u32::from_ne_bytes([event_buf[10], event_buf[11], event_buf[12], event_buf[13]]);
        let payload = event_buf[14..14 + len].to_vec();
        event_buf.drain(..14 + len);
        let payload_str = String::from_utf8_lossy(&payload).to_string();
        let type_name = match kind & !I3_EVENT_BIT {
            0 => "workspace",
            1 => "output",
            2 => "mode",
            3 => "window",
            4 => "barconfig_update",
            5 => "binding",
            6 => "shutdown",
            7 => "tick",
            _ => "unknown",
        }
        .to_string();
        push_wm_msg(
            inbox,
            WmMessage::Event {
                kind: WmKind::I3,
                name: type_name,
                data: payload_str.clone(),
                payload_json: Some(payload_str.clone()),
            },
        );
        apply_i3_event(state, kind, &payload_str);
        push_wm_msg(inbox, WmMessage::Snapshot(state.clone()));
        let event_kind = kind & !I3_EVENT_BIT;
        if event_kind == 1 || event_kind == 3 || event_kind == 6 {
            refresh.store(true, Ordering::SeqCst);
        }
    }
    Ok(())
}

fn i3_worker(
    env: WmEnv,
    inbox: Arc<Mutex<Vec<WmMessage>>>,
    refresh: Arc<AtomicBool>,
    commands: Arc<Mutex<Vec<PendingWmCommand>>>,
    stop: Arc<AtomicBool>,
) {
    let mut backoff = 50u64;
    while !stop.load(Ordering::SeqCst) {
        let Some(socket_path) = env.i3_sock.as_ref().map(PathBuf::from) else {
            sleep_stop(&stop, backoff);
            backoff = (backoff * 2).min(1000);
            continue;
        };
        let result = (|| -> Result<(), String> {
            let mut request_stream =
                UnixStream::connect(&socket_path).map_err(|e| e.to_string())?;
            let _ = request_stream.set_read_timeout(Some(Duration::from_secs(2)));
            let _ = request_stream.set_write_timeout(Some(Duration::from_secs(2)));
            let mut event_stream = UnixStream::connect(&socket_path).map_err(|e| e.to_string())?;
            let _ = event_stream.set_read_timeout(Some(Duration::from_secs(2)));
            let _ = event_stream.set_write_timeout(Some(Duration::from_secs(2)));
            let subscribe = serde_json::json!(["workspace", "output", "window", "shutdown"])
                .to_string();
            let mut event_buf: Vec<u8> = Vec::new();
            event_stream
                .write_all(&i3_encode(2, subscribe.as_bytes()))
                .map_err(|e| e.to_string())?;
            event_stream.flush().map_err(|e| e.to_string())?;
            let reply = loop {
                let (kind, payload) = i3_read_frame(&mut event_stream, &mut event_buf)?;
                if kind == 2 {
                    break payload;
                }
            };
            let reply_value: serde_json::Value =
                serde_json::from_slice(&reply).map_err(|e| e.to_string())?;
            if reply_value.get("success").and_then(serde_json::Value::as_bool) != Some(true) {
                return Err("i3 subscribe rejected".into());
            }
            let _ = event_stream.set_read_timeout(Some(Duration::from_millis(20)));
            push_wm_msg(
                &inbox,
                WmMessage::State {
                    kind: WmKind::I3,
                    connected: true,
                    error: None,
                },
            );
            let mut state = WmSnapshot::default();
            state.kind = WmKind::I3;
            let mut have_snapshot = false;
            loop {
                if stop.load(Ordering::SeqCst) {
                    return Ok(());
                }
                if refresh.swap(false, Ordering::SeqCst) || !have_snapshot {
                    let workspaces = i3_request_text(&mut request_stream, 1, &[])?;
                    let outputs = i3_request_text(&mut request_stream, 3, &[])?;
                    let tree = i3_request_text(&mut request_stream, 4, &[])?;
                    let _version = i3_request_text(&mut request_stream, 7, &[]).unwrap_or_default();
                    state = i3_snapshot_from_json(&workspaces, &outputs, &tree)?;
                    have_snapshot = true;
                    push_wm_msg(&inbox, WmMessage::Snapshot(state.clone()));
                }
                let pending: Vec<PendingWmCommand> = {
                    let mut guard = commands.lock().unwrap();
                    guard.drain(..).collect()
                };
                for item in pending {
                    let ok = i3_execute_action(&mut request_stream, &state, &item.action);
                    let _ = item.reply.send(ok);
                }
                drain_i3_event_frames(&inbox, &mut state, &refresh, &mut event_buf)?;
                let mut chunk = [0u8; 4096];
                match event_stream.read(&mut chunk) {
                    Ok(0) => return Err("i3 event socket closed".into()),
                    Ok(n) => {
                        event_buf.extend_from_slice(&chunk[..n]);
                        drain_i3_event_frames(&inbox, &mut state, &refresh, &mut event_buf)?;
                    }
                    Err(err)
                        if matches!(
                            err.kind(),
                            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                        ) || err.kind() == std::io::ErrorKind::Interrupted => {}
                    Err(err) => return Err(err.to_string()),
                }
            }
        })();
        if let Err(err) = result {
            push_wm_msg(
                &inbox,
                WmMessage::State {
                    kind: WmKind::I3,
                    connected: false,
                    error: Some(err),
                },
            );
        }
        let pending: Vec<PendingWmCommand> = {
            let mut guard = commands.lock().unwrap();
            guard.drain(..).collect()
        };
        for item in pending {
            let _ = item.reply.send(false);
        }
        sleep_stop(&stop, backoff);
        backoff = (backoff * 2).min(1000);
    }
}

fn json_to_qml(value: &serde_json::Value) -> QmlValue {
    match value {
        serde_json::Value::Null => QmlValue::Null,
        serde_json::Value::Bool(b) => QmlValue::Bool(*b),
        serde_json::Value::Number(n) => QmlValue::Number(n.as_f64().unwrap_or(0.0)),
        serde_json::Value::String(s) => QmlValue::String(s.clone()),
        serde_json::Value::Array(items) => {
            QmlValue::Array(items.iter().map(json_to_qml).collect())
        }
        serde_json::Value::Object(map) => {
            let mut out = BTreeMap::new();
            for (k, v) in map {
                out.insert(k.clone(), json_to_qml(v));
            }
            QmlValue::Map(out)
        }
    }
}

fn screen_display_name(engine: &Engine, value: &QmlValue) -> String {
    match value {
        QmlValue::String(s) => s.clone(),
        QmlValue::Object(id) => engine
            .get_property(*id, "name")
            .ok()
            .map(|v| v.to_js_string())
            .unwrap_or_default(),
        QmlValue::Map(map) => map
            .get("name")
            .map(QmlValue::to_js_string)
            .unwrap_or_default(),
        _ => String::new(),
    }
}

fn screen_value(engine: &Engine, name: &str) -> QmlValue {
    if let Some(quickshell) = engine
        .global_value("Quickshell")
        .and_then(|v| v.as_object())
    {
        if let Ok(QmlValue::Array(screens)) = engine.get_property(quickshell, "screens") {
            for screen in screens {
                if let Some(id) = screen.as_object() {
                    if engine
                        .get_property(id, "name")
                        .ok()
                        .map(|v| v.to_js_string())
                        .as_deref()
                        == Some(name)
                    {
                        return QmlValue::Object(id);
                    }
                }
            }
        }
    }
    QmlValue::String(name.to_string())
}

fn model_of_ids(ids: Vec<ObjectId>) -> QmlValue {
    let count = ids.len() as f64;
    let mut map = BTreeMap::new();
    map.insert("count".into(), QmlValue::Number(count));
    map.insert("length".into(), QmlValue::Number(count));
    map.insert(
        "values".into(),
        QmlValue::Array(ids.into_iter().map(QmlValue::Object).collect()),
    );
    QmlValue::Map(map)
}

fn set_prop_emit(
    engine: &mut Engine,
    object: ObjectId,
    property: &str,
    value: QmlValue,
    signal: &str,
) -> bool {
    let changed = set_if_changed(engine, object, property, value);
    if changed && !signal.is_empty() {
        let _ = engine.emit_signal(object, signal, Vec::new());
    }
    changed
}

fn ensure_object(
    engine: &mut Engine,
    map: &mut HashMap<String, ObjectId>,
    key: &str,
    type_name: &str,
    parent: Option<ObjectId>,
) -> ObjectId {
    if let Some(id) = map
        .get(key)
        .copied()
        .filter(|id| engine.object(*id).is_some_and(|o| !o.destroyed))
    {
        return id;
    }
    let id = engine.create_object(type_name, parent);
    map.insert(key.to_string(), id);
    id
}

fn destroy_stale_objects(
    engine: &mut Engine,
    map: &mut HashMap<String, ObjectId>,
    keep: &[String],
) {
    let stale: Vec<String> = map
        .keys()
        .filter(|key| !keep.iter().any(|k| k == *key))
        .cloned()
        .collect();
    for key in stale {
        if let Some(id) = map.remove(&key) {
            if engine.object(id).is_some() {
                engine.destroy_object(id);
            }
        }
    }
}

fn global_object(engine: &Engine, name: &str, type_name: &str) -> Option<ObjectId> {
    engine
        .global_value(name)
        .and_then(|v| v.as_object())
        .or_else(|| {
            engine
                .object_ids()
                .into_iter()
                .find(|id| engine.type_name(*id) == Some(type_name))
        })
}

fn apply_wm_messages(engine: &mut Engine, state: &mut PlatformState, messages: Vec<WmMessage>) {
    for message in messages {
        match message {
            WmMessage::State {
                kind,
                connected,
                error,
            } => {
                let was = state.wm.connected;
                state.wm.connected = connected;
                if kind == WmKind::I3 {
                    let changed = state.wm.i3_connected != connected;
                    state.wm.i3_connected = connected;
                    if connected && changed {
                        if let Some(i3) = global_object(engine, "I3", "I3") {
                            let _ = engine.emit_signal(i3, "connected", Vec::new());
                        }
                    }
                }
                if kind == WmKind::Hyprland && connected && !was {
                    // Socket paths are already seeded from the environment; broadcast
                    // focus signals once the first snapshot arrives.
                }
                let _ = error;
            }
            WmMessage::Event {
                kind,
                name,
                data,
                payload_json,
            } => emit_wm_event(engine, state, kind, &name, &data, payload_json.as_deref()),
            WmMessage::Snapshot(snapshot) => {
                state.wm.snapshot = snapshot.clone();
                state.wm.connected = true;
                apply_wm_snapshot(engine, state, &snapshot);
            }
        }
    }
}

fn emit_wm_event(
    engine: &mut Engine,
    state: &mut PlatformState,
    kind: WmKind,
    name: &str,
    data: &str,
    payload_json: Option<&str>,
) {
    match kind {
        WmKind::Hyprland => {
            let Some(hyprland) = global_object(engine, "Hyprland", "Hyprland") else {
                return;
            };
            let event = match state.wm.hypr_event_obj {
                Some(id) if engine.object(id).is_some() => id,
                _ => {
                    let id = engine.create_object("HyprlandEvent", None);
                    state.wm.hypr_event_obj = Some(id);
                    id
                }
            };
            let _ = set_if_changed(engine, event, "name", QmlValue::String(name.to_string()));
            let _ = set_if_changed(engine, event, "data", QmlValue::String(data.to_string()));
            let _ = engine.emit_signal(hyprland, "rawEvent", vec![QmlValue::Object(event)]);
        }
        WmKind::I3 => {
            let Some(i3) = global_object(engine, "I3", "I3") else {
                return;
            };
            let event = match state.wm.i3_event_obj {
                Some(id) if engine.object(id).is_some() => id,
                _ => {
                    let id = engine.create_object("I3Event", None);
                    state.wm.i3_event_obj = Some(id);
                    id
                }
            };
            let _ = set_if_changed(engine, event, "type", QmlValue::String(name.to_string()));
            let data_value = payload_json
                .and_then(|text| serde_json::from_str::<serde_json::Value>(text).ok())
                .map(|v| json_to_qml(&v))
                .unwrap_or_else(|| QmlValue::String(data.to_string()));
            let _ = set_if_changed(engine, event, "data", data_value);
            let _ = engine.emit_signal(i3, "rawEvent", vec![QmlValue::Object(event)]);
        }
        WmKind::None => {}
    }
}

fn apply_wm_snapshot(engine: &mut Engine, state: &mut PlatformState, snapshot: &WmSnapshot) {
    match snapshot.kind {
        WmKind::Hyprland => {
            update_hypr_qml(engine, state, snapshot);
            clear_i3_qml(engine, state);
        }
        WmKind::I3 => {
            update_i3_qml(engine, state, snapshot);
            clear_hypr_qml(engine, state);
        }
        WmKind::None => {}
    }
    update_generic_wm(engine, state, snapshot);
    update_screen_projections(engine, state, snapshot);
    update_toplevel_manager(engine, state, snapshot);
}

fn clear_hypr_qml(engine: &mut Engine, state: &mut PlatformState) {
    let Some(hyprland) = global_object(engine, "Hyprland", "Hyprland") else {
        return;
    };
    let _ = set_if_changed(engine, hyprland, "workspaces", model_of_ids(Vec::new()));
    let _ = set_if_changed(engine, hyprland, "monitors", model_of_ids(Vec::new()));
    let _ = set_if_changed(engine, hyprland, "clients", QmlValue::Array(Vec::new()));
    let _ = set_if_changed(engine, hyprland, "toplevels", model_of_ids(Vec::new()));
    let _ = set_if_changed(engine, hyprland, "focusedWorkspace", QmlValue::Null);
    let _ = set_if_changed(engine, hyprland, "focusedMonitor", QmlValue::Null);
    let _ = set_if_changed(engine, hyprland, "activeWindow", QmlValue::Null);
    let _ = set_if_changed(engine, hyprland, "activeToplevel", QmlValue::Null);
    let keys: Vec<String> = state.wm.hypr_workspaces.keys().cloned().collect();
    destroy_stale_objects(engine, &mut state.wm.hypr_workspaces, &[]);
    let _ = keys;
    destroy_stale_objects(engine, &mut state.wm.hypr_monitors, &[]);
    destroy_stale_objects(engine, &mut state.wm.hypr_toplevels, &[]);
    state.wm.hypr_focused_ws = None;
    state.wm.hypr_focused_mon = None;
    state.wm.hypr_active_window = None;
}

fn clear_i3_qml(engine: &mut Engine, state: &mut PlatformState) {
    let Some(i3) = global_object(engine, "I3", "I3") else {
        return;
    };
    let _ = set_if_changed(engine, i3, "workspaces", model_of_ids(Vec::new()));
    let _ = set_if_changed(engine, i3, "monitors", model_of_ids(Vec::new()));
    let _ = set_if_changed(engine, i3, "focusedWorkspace", QmlValue::Null);
    let _ = set_if_changed(engine, i3, "focusedMonitor", QmlValue::Null);
    destroy_stale_objects(engine, &mut state.wm.i3_workspaces, &[]);
    destroy_stale_objects(engine, &mut state.wm.i3_monitors, &[]);
    state.wm.i3_focused_ws = None;
    state.wm.i3_focused_mon = None;
}

fn update_hypr_qml(engine: &mut Engine, state: &mut PlatformState, snapshot: &WmSnapshot) {
    let Some(hyprland) = global_object(engine, "Hyprland", "Hyprland") else {
        return;
    };
    let monitor_keys: Vec<String> = snapshot.screens.iter().map(|s| s.name.clone()).collect();
    let ws_keys: Vec<String> = snapshot.windowsets.iter().map(|w| w.id.clone()).collect();
    let win_keys: Vec<String> = snapshot.windows.iter().map(|w| w.id.clone()).collect();
    for screen in &snapshot.screens {
        let obj = ensure_object(
            engine,
            &mut state.wm.hypr_monitors,
            &screen.name,
            "HyprlandMonitor",
            Some(hyprland),
        );
        set_prop_emit(engine, obj, "id", QmlValue::Number(snapshot.screens.iter().position(|s| s.name == screen.name).unwrap_or(0) as f64), "");
        set_prop_emit(engine, obj, "name", QmlValue::String(screen.name.clone()), "nameChanged");
        set_prop_emit(engine, obj, "description", QmlValue::String(screen.description.clone()), "descriptionChanged");
        set_prop_emit(engine, obj, "width", QmlValue::Number(screen.width as f64), "widthChanged");
        set_prop_emit(engine, obj, "height", QmlValue::Number(screen.height as f64), "heightChanged");
        set_prop_emit(engine, obj, "x", QmlValue::Number(screen.x as f64), "xChanged");
        set_prop_emit(engine, obj, "y", QmlValue::Number(screen.y as f64), "yChanged");
        set_prop_emit(engine, obj, "scale", QmlValue::Number(screen.scale as f64), "scaleChanged");
        set_prop_emit(engine, obj, "focused", QmlValue::Bool(snapshot.focus.focused_screen.as_deref() == Some(screen.name.as_str())), "focusedChanged");
        let _ = set_if_changed(engine, obj, "lastIpcObject", json_to_qml(&screen.raw));
    }
    for ws in &snapshot.windowsets {
        let obj = ensure_object(
            engine,
            &mut state.wm.hypr_workspaces,
            &ws.id,
            "HyprlandWorkspace",
            Some(hyprland),
        );
        let numeric_id = ws
            .coordinates
            .first()
            .copied()
            .unwrap_or_else(|| ws.id.parse::<i32>().unwrap_or(0));
        let focused = snapshot.focus.focused_workspace.as_deref() == Some(ws.id.as_str());
        let has_fullscreen = snapshot.windows.iter().any(|w| {
            w.workspace.as_deref() == Some(ws.id.as_str()) && w.fullscreen
        });
        set_prop_emit(engine, obj, "id", QmlValue::Number(numeric_id as f64), "idChanged");
        set_prop_emit(engine, obj, "name", QmlValue::String(ws.name.clone()), "nameChanged");
        set_prop_emit(engine, obj, "focused", QmlValue::Bool(focused), "focusedChanged");
        set_prop_emit(engine, obj, "active", QmlValue::Bool(ws.active), "activeChanged");
        set_prop_emit(engine, obj, "urgent", QmlValue::Bool(ws.urgent), "urgentChanged");
        set_prop_emit(engine, obj, "hasFullscreen", QmlValue::Bool(has_fullscreen), "hasFullscreenChanged");
        let _ = set_if_changed(engine, obj, "lastIpcObject", json_to_qml(&ws.raw));
        let _ = set_if_changed(engine, obj, "__wmId", QmlValue::String(ws.id.clone()));
    }
    for window in &snapshot.windows {
        let obj = ensure_object(
            engine,
            &mut state.wm.hypr_toplevels,
            &window.id,
            "HyprlandToplevel",
            Some(hyprland),
        );
        set_prop_emit(engine, obj, "address", QmlValue::String(window.id.clone()), "addressChanged");
        set_prop_emit(engine, obj, "title", QmlValue::String(window.title.clone()), "titleChanged");
        set_prop_emit(engine, obj, "appClass", QmlValue::String(window.app_id.clone()), "");
        let focused = snapshot.focus.focused_window.as_deref() == Some(window.id.as_str())
            || window.focused;
        set_prop_emit(engine, obj, "focused", QmlValue::Bool(focused), "");
        set_prop_emit(engine, obj, "activated", QmlValue::Bool(focused), "activatedChanged");
        set_prop_emit(engine, obj, "urgent", QmlValue::Bool(window.urgent), "urgentChanged");
        let _ = set_if_changed(engine, obj, "lastIpcObject", json_to_qml(&window.raw));
        let _ = set_if_changed(engine, obj, "__wmId", QmlValue::String(window.id.clone()));
    }
    // Link references after all objects exist.
    for screen in &snapshot.screens {
        let Some(mon_obj) = state.wm.hypr_monitors.get(&screen.name).copied() else {
            continue;
        };
        let active_ws = snapshot
            .windowsets
            .iter()
            .find(|ws| {
                ws.active
                    && ws
                        .projection
                        .as_deref()
                        .is_some_and(|p| p == format!("monitor:{}", screen.name))
            })
            .or_else(|| {
                snapshot
                    .focus
                    .focused_workspace
                    .as_ref()
                    .filter(|_| snapshot.focus.focused_screen.as_deref() == Some(screen.name.as_str()))
                    .and_then(|id| snapshot.windowsets.iter().find(|ws| &ws.id == id))
            });
        let active_obj = active_ws
            .and_then(|ws| state.wm.hypr_workspaces.get(&ws.id).copied())
            .map(QmlValue::Object)
            .unwrap_or(QmlValue::Null);
        set_prop_emit(engine, mon_obj, "activeWorkspace", active_obj, "activeWorkspaceChanged");
    }
    for ws in &snapshot.windowsets {
        let Some(ws_obj) = state.wm.hypr_workspaces.get(&ws.id).copied() else {
            continue;
        };
        let monitor_name = ws.projection.as_deref().and_then(|p| p.strip_prefix("monitor:"));
        let mon_obj = monitor_name
            .and_then(|name| state.wm.hypr_monitors.get(name).copied())
            .map(QmlValue::Object)
            .unwrap_or(QmlValue::Null);
        set_prop_emit(engine, ws_obj, "monitor", mon_obj, "monitorChanged");
        let toplevels: Vec<QmlValue> = snapshot
            .windows
            .iter()
            .filter(|w| w.workspace.as_deref() == Some(ws.id.as_str()))
            .filter_map(|w| state.wm.hypr_toplevels.get(&w.id).copied())
            .map(QmlValue::Object)
            .collect();
        let _ = set_if_changed(engine, ws_obj, "toplevels", QmlValue::Array(toplevels));
    }
    for window in &snapshot.windows {
        let Some(obj) = state.wm.hypr_toplevels.get(&window.id).copied() else {
            continue;
        };
        let ws_obj = window
            .workspace
            .as_ref()
            .and_then(|id| state.wm.hypr_workspaces.get(id).copied())
            .map(QmlValue::Object)
            .unwrap_or(QmlValue::Null);
        set_prop_emit(engine, obj, "workspace", ws_obj, "workspaceChanged");
        let mon_obj = window
            .screen
            .as_ref()
            .and_then(|name| state.wm.hypr_monitors.get(name).copied())
            .map(QmlValue::Object)
            .unwrap_or(QmlValue::Null);
        set_prop_emit(engine, obj, "monitor", mon_obj, "monitorChanged");
    }
    // Provider-level focus/active references and models.
    let focused_ws = snapshot
        .focus
        .focused_workspace
        .as_ref()
        .and_then(|id| state.wm.hypr_workspaces.get(id).copied());
    if state.wm.hypr_focused_ws != focused_ws {
        state.wm.hypr_focused_ws = focused_ws;
        let _ = set_if_changed(
            engine,
            hyprland,
            "focusedWorkspace",
            focused_ws.map(QmlValue::Object).unwrap_or(QmlValue::Null),
        );
        let _ = engine.emit_signal(hyprland, "focusedWorkspaceChanged", Vec::new());
    }
    let focused_mon = snapshot
        .focus
        .focused_screen
        .as_ref()
        .and_then(|name| state.wm.hypr_monitors.get(name).copied());
    if state.wm.hypr_focused_mon != focused_mon {
        state.wm.hypr_focused_mon = focused_mon;
        let _ = set_if_changed(
            engine,
            hyprland,
            "focusedMonitor",
            focused_mon.map(QmlValue::Object).unwrap_or(QmlValue::Null),
        );
        let _ = engine.emit_signal(hyprland, "focusedMonitorChanged", Vec::new());
    }
    let active_window = snapshot
        .focus
        .focused_window
        .as_ref()
        .or_else(|| snapshot.windows.iter().find(|w| w.focused).map(|w| &w.id))
        .and_then(|id| state.wm.hypr_toplevels.get(id).copied());
    if state.wm.hypr_active_window != active_window {
        state.wm.hypr_active_window = active_window;
        let value = active_window.map(QmlValue::Object).unwrap_or(QmlValue::Null);
        let _ = set_if_changed(engine, hyprland, "activeToplevel", value.clone());
        let _ = set_if_changed(engine, hyprland, "activeWindow", value);
        let _ = engine.emit_signal(hyprland, "activeToplevelChanged", Vec::new());
    }
    let workspace_objs: Vec<ObjectId> = snapshot
        .windowsets
        .iter()
        .filter_map(|ws| state.wm.hypr_workspaces.get(&ws.id).copied())
        .collect();
    let monitor_objs: Vec<ObjectId> = snapshot
        .screens
        .iter()
        .filter_map(|s| state.wm.hypr_monitors.get(&s.name).copied())
        .collect();
    let window_objs: Vec<ObjectId> = snapshot
        .windows
        .iter()
        .filter_map(|w| state.wm.hypr_toplevels.get(&w.id).copied())
        .collect();
    let _ = set_if_changed(engine, hyprland, "workspaces", model_of_ids(workspace_objs));
    let _ = set_if_changed(engine, hyprland, "monitors", model_of_ids(monitor_objs));
    let _ = set_if_changed(engine, hyprland, "clients", QmlValue::Array(Vec::new()));
    let _ = set_if_changed(engine, hyprland, "toplevels", model_of_ids(window_objs));
    destroy_stale_objects(engine, &mut state.wm.hypr_monitors, &monitor_keys);
    destroy_stale_objects(engine, &mut state.wm.hypr_workspaces, &ws_keys);
    destroy_stale_objects(engine, &mut state.wm.hypr_toplevels, &win_keys);
}

fn update_i3_qml(engine: &mut Engine, state: &mut PlatformState, snapshot: &WmSnapshot) {
    let Some(i3) = global_object(engine, "I3", "I3") else {
        return;
    };
    let monitor_keys: Vec<String> = snapshot.screens.iter().map(|s| s.name.clone()).collect();
    let ws_keys: Vec<String> = snapshot.windowsets.iter().map(|w| w.id.clone()).collect();
    for (index, screen) in snapshot.screens.iter().enumerate() {
        let obj = ensure_object(
            engine,
            &mut state.wm.i3_monitors,
            &screen.name,
            "I3Monitor",
            Some(i3),
        );
        set_prop_emit(engine, obj, "id", QmlValue::Number(index as f64), "idChanged");
        set_prop_emit(engine, obj, "name", QmlValue::String(screen.name.clone()), "nameChanged");
        set_prop_emit(engine, obj, "focused", QmlValue::Bool(snapshot.focus.focused_screen.as_deref() == Some(screen.name.as_str())), "focusedChanged");
        set_prop_emit(engine, obj, "power", QmlValue::Bool(true), "powerChanged");
        set_prop_emit(engine, obj, "x", QmlValue::Number(screen.x as f64), "xChanged");
        set_prop_emit(engine, obj, "y", QmlValue::Number(screen.y as f64), "yChanged");
        set_prop_emit(engine, obj, "width", QmlValue::Number(screen.width as f64), "widthChanged");
        set_prop_emit(engine, obj, "height", QmlValue::Number(screen.height as f64), "heightChanged");
        set_prop_emit(engine, obj, "scale", QmlValue::Number(screen.scale as f64), "scaleChanged");
        let _ = set_if_changed(engine, obj, "lastIpcObject", json_to_qml(&screen.raw));
    }
    for (index, ws) in snapshot.windowsets.iter().enumerate() {
        let obj = ensure_object(
            engine,
            &mut state.wm.i3_workspaces,
            &ws.id,
            "I3Workspace",
            Some(i3),
        );
        let numeric_id = ws
            .coordinates
            .first()
            .copied()
            .unwrap_or(index as i32);
        let focused = snapshot.focus.focused_workspace.as_deref() == Some(ws.id.as_str());
        set_prop_emit(engine, obj, "id", QmlValue::Number(numeric_id as f64), "idChanged");
        set_prop_emit(engine, obj, "name", QmlValue::String(ws.name.clone()), "nameChanged");
        set_prop_emit(engine, obj, "num", QmlValue::Number(numeric_id as f64), "");
        set_prop_emit(engine, obj, "number", QmlValue::Number(numeric_id as f64), "numberChanged");
        set_prop_emit(engine, obj, "focused", QmlValue::Bool(focused), "focusedChanged");
        set_prop_emit(engine, obj, "active", QmlValue::Bool(ws.active), "activeChanged");
        set_prop_emit(engine, obj, "urgent", QmlValue::Bool(ws.urgent), "urgentChanged");
        let _ = set_if_changed(engine, obj, "lastIpcObject", json_to_qml(&ws.raw));
        let _ = set_if_changed(engine, obj, "__wmId", QmlValue::String(ws.id.clone()));
    }
    for screen in &snapshot.screens {
        let Some(mon_obj) = state.wm.i3_monitors.get(&screen.name).copied() else {
            continue;
        };
        let active_ws = snapshot.windowsets.iter().find(|ws| {
            ws.projection.as_deref() == Some(format!("output:{}", screen.name).as_str())
                && (ws.active || snapshot.focus.focused_workspace.as_deref() == Some(ws.id.as_str()))
        });
        let ws_val = active_ws
            .and_then(|ws| state.wm.i3_workspaces.get(&ws.id).copied())
            .map(QmlValue::Object)
            .unwrap_or(QmlValue::Null);
        set_prop_emit(engine, mon_obj, "activeWorkspace", ws_val.clone(), "activeWorkspaceChanged");
        set_prop_emit(engine, mon_obj, "focusedWorkspace", ws_val, "");
    }
    for ws in &snapshot.windowsets {
        let Some(obj) = state.wm.i3_workspaces.get(&ws.id).copied() else {
            continue;
        };
        let output = ws.projection.as_deref().and_then(|p| p.strip_prefix("output:"));
        let mon_val = output
            .and_then(|name| state.wm.i3_monitors.get(name).copied())
            .map(QmlValue::Object)
            .unwrap_or(QmlValue::Null);
        set_prop_emit(engine, obj, "monitor", mon_val, "monitorChanged");
    }
    let focused_ws = snapshot
        .focus
        .focused_workspace
        .as_ref()
        .and_then(|id| state.wm.i3_workspaces.get(id).copied());
    if state.wm.i3_focused_ws != focused_ws {
        state.wm.i3_focused_ws = focused_ws;
        let _ = set_if_changed(
            engine,
            i3,
            "focusedWorkspace",
            focused_ws.map(QmlValue::Object).unwrap_or(QmlValue::Null),
        );
        let _ = engine.emit_signal(i3, "focusedWorkspaceChanged", Vec::new());
    }
    let focused_mon = snapshot
        .focus
        .focused_screen
        .as_ref()
        .and_then(|name| state.wm.i3_monitors.get(name).copied());
    if state.wm.i3_focused_mon != focused_mon {
        state.wm.i3_focused_mon = focused_mon;
        let _ = set_if_changed(
            engine,
            i3,
            "focusedMonitor",
            focused_mon.map(QmlValue::Object).unwrap_or(QmlValue::Null),
        );
        let _ = engine.emit_signal(i3, "focusedMonitorChanged", Vec::new());
    }
    let workspace_objs: Vec<ObjectId> = snapshot
        .windowsets
        .iter()
        .filter_map(|ws| state.wm.i3_workspaces.get(&ws.id).copied())
        .collect();
    let monitor_objs: Vec<ObjectId> = snapshot
        .screens
        .iter()
        .filter_map(|s| state.wm.i3_monitors.get(&s.name).copied())
        .collect();
    let _ = set_if_changed(engine, i3, "workspaces", model_of_ids(workspace_objs));
    let _ = set_if_changed(engine, i3, "monitors", model_of_ids(monitor_objs));
    destroy_stale_objects(engine, &mut state.wm.i3_monitors, &monitor_keys);
    destroy_stale_objects(engine, &mut state.wm.i3_workspaces, &ws_keys);
}

fn update_generic_wm(engine: &mut Engine, state: &mut PlatformState, snapshot: &WmSnapshot) {
    let Some(wm) = global_object(engine, "WindowManager", "WindowManager") else {
        return;
    };
    let ws_keys: Vec<String> = snapshot.windowsets.iter().map(|w| w.id.clone()).collect();
    for ws in &snapshot.windowsets {
        let obj = ensure_object(
            engine,
            &mut state.wm.wm_windowsets,
            &ws.id,
            "Windowset",
            Some(wm),
        );
        let _ = set_if_changed(engine, obj, "__wmId", QmlValue::String(ws.id.clone()));
        set_prop_emit(engine, obj, "id", QmlValue::String(ws.id.clone()), "idChanged");
        set_prop_emit(engine, obj, "name", QmlValue::String(ws.name.clone()), "nameChanged");
        let coords: Vec<QmlValue> = ws
            .coordinates
            .iter()
            .map(|c| QmlValue::Number(*c as f64))
            .collect();
        set_prop_emit(engine, obj, "coordinates", QmlValue::Array(coords), "coordinatesChanged");
        set_prop_emit(engine, obj, "active", QmlValue::Bool(ws.active), "activeChanged");
        set_prop_emit(engine, obj, "shouldDisplay", QmlValue::Bool(ws.should_display), "shouldDisplayChanged");
        set_prop_emit(engine, obj, "urgent", QmlValue::Bool(ws.urgent), "urgentChanged");
        set_prop_emit(engine, obj, "canActivate", QmlValue::Bool(ws.can_activate), "canActivateChanged");
        set_prop_emit(engine, obj, "canDeactivate", QmlValue::Bool(ws.can_deactivate), "canDeactivateChanged");
        set_prop_emit(engine, obj, "canRemove", QmlValue::Bool(ws.can_remove), "canRemoveChanged");
        set_prop_emit(engine, obj, "canSetProjection", QmlValue::Bool(ws.can_set_projection), "canSetProjectionChanged");
    }
    let proj_keys: Vec<String> = snapshot.projections.iter().map(|p| p.id.clone()).collect();
    for projection in &snapshot.projections {
        let obj = ensure_object(
            engine,
            &mut state.wm.wm_projections,
            &projection.id,
            "WindowsetProjection",
            Some(wm),
        );
        let _ = set_if_changed(engine, obj, "__wmId", QmlValue::String(projection.id.clone()));
        let screens: Vec<QmlValue> = projection
            .screens
            .iter()
            .map(|name| screen_value(engine, name))
            .collect();
        let ws_values: Vec<QmlValue> = projection
            .windowsets
            .iter()
            .filter_map(|id| state.wm.wm_windowsets.get(id).copied())
            .map(QmlValue::Object)
            .collect();
        let screens_changed = set_if_changed(engine, obj, "screens", QmlValue::Array(screens));
        if screens_changed {
            let _ = engine.emit_signal(obj, "screensChanged", Vec::new());
        }
        let ws_changed = set_if_changed(engine, obj, "windowsets", QmlValue::Array(ws_values));
        if ws_changed {
            let _ = engine.emit_signal(obj, "windowsetsChanged", Vec::new());
        }
    }
    for ws in &snapshot.windowsets {
        let Some(obj) = state.wm.wm_windowsets.get(&ws.id).copied() else {
            continue;
        };
        let projection_val = ws
            .projection
            .as_ref()
            .and_then(|id| state.wm.wm_projections.get(id).copied())
            .map(QmlValue::Object)
            .unwrap_or(QmlValue::Null);
        set_prop_emit(engine, obj, "projection", projection_val, "projectionChanged");
    }
    let ws_objs: Vec<ObjectId> = snapshot
        .windowsets
        .iter()
        .filter_map(|ws| state.wm.wm_windowsets.get(&ws.id).copied())
        .collect();
    let proj_objs: Vec<ObjectId> = snapshot
        .projections
        .iter()
        .filter_map(|p| state.wm.wm_projections.get(&p.id).copied())
        .collect();
    let _ = set_if_changed(
        engine,
        wm,
        "windowsets",
        QmlValue::Array(ws_objs.into_iter().map(QmlValue::Object).collect()),
    );
    let _ = set_if_changed(
        engine,
        wm,
        "windowsetProjections",
        QmlValue::Array(proj_objs.into_iter().map(QmlValue::Object).collect()),
    );
    destroy_stale_objects(engine, &mut state.wm.wm_windowsets, &ws_keys);
    destroy_stale_objects(engine, &mut state.wm.wm_projections, &proj_keys);
}

fn update_screen_projections(engine: &mut Engine, state: &mut PlatformState, snapshot: &WmSnapshot) {
    let entries: Vec<(String, ObjectId)> = state
        .projector
        .values()
        .flat_map(|map| map.iter().map(|(k, v)| (k.clone(), *v)))
        .collect();
    for (screen_name, projection_id) in entries {
        if engine.object(projection_id).is_none() {
            continue;
        }
        let ids: Vec<String> = if let Some(projection) = snapshot
            .projections
            .iter()
            .find(|p| p.screens.iter().any(|s| s == &screen_name))
        {
            projection.windowsets.clone()
        } else if snapshot.projections.is_empty() {
            snapshot.windowsets.iter().map(|w| w.id.clone()).collect()
        } else {
            Vec::new()
        };
        let ws_values: Vec<QmlValue> = ids
            .iter()
            .filter_map(|id| state.wm.wm_windowsets.get(id).copied())
            .map(QmlValue::Object)
            .collect();
        let _ = set_if_changed(
            engine,
            projection_id,
            "windowsets",
            QmlValue::Array(ws_values),
        );
    }
}

fn update_toplevel_manager(
    engine: &mut Engine,
    state: &mut PlatformState,
    snapshot: &WmSnapshot,
) {
    let Some(tm) = global_object(engine, "ToplevelManager", "ToplevelManager") else {
        return;
    };
    let win_keys: Vec<String> = snapshot.windows.iter().map(|w| w.id.clone()).collect();
    for window in &snapshot.windows {
        let obj = ensure_object(
            engine,
            &mut state.wm.toplevel_objs,
            &window.id,
            "Toplevel",
            Some(tm),
        );
        let _ = set_if_changed(engine, obj, "__wmId", QmlValue::String(window.id.clone()));
        let focused = snapshot.focus.focused_window.as_deref() == Some(window.id.as_str())
            || window.focused;
        set_prop_emit(engine, obj, "title", QmlValue::String(window.title.clone()), "titleChanged");
        set_prop_emit(engine, obj, "appId", QmlValue::String(window.app_id.clone()), "appIdChanged");
        set_prop_emit(engine, obj, "activated", QmlValue::Bool(focused), "activatedChanged");
        set_prop_emit(engine, obj, "maximized", QmlValue::Bool(false), "maximizedChanged");
        set_prop_emit(engine, obj, "fullscreen", QmlValue::Bool(window.fullscreen), "fullscreenChanged");
        set_prop_emit(engine, obj, "minimized", QmlValue::Bool(!window.mapped), "minimizedChanged");
        set_prop_emit(engine, obj, "visible", QmlValue::Bool(window.mapped), "");
        set_prop_emit(engine, obj, "width", QmlValue::Number(window.width as f64), "");
        set_prop_emit(engine, obj, "height", QmlValue::Number(window.height as f64), "");
        let screens = window
            .screen
            .as_ref()
            .map(|name| QmlValue::Array(vec![screen_value(engine, name)]))
            .unwrap_or_else(|| QmlValue::Array(Vec::new()));
        let _ = set_if_changed(engine, obj, "screens", screens);
        let _ = set_if_changed(engine, obj, "parent", QmlValue::Null);
    }
    let toplevel_objs: Vec<ObjectId> = snapshot
        .windows
        .iter()
        .filter_map(|w| state.wm.toplevel_objs.get(&w.id).copied())
        .collect();
    let _ = set_if_changed(engine, tm, "toplevels", model_of_ids(toplevel_objs));
    let active = snapshot
        .focus
        .focused_window
        .as_ref()
        .or_else(|| snapshot.windows.iter().find(|w| w.focused).map(|w| &w.id))
        .and_then(|id| state.wm.toplevel_objs.get(id).copied());
    if state.wm.tm_active != active {
        state.wm.tm_active = active;
        let _ = set_if_changed(
            engine,
            tm,
            "activeToplevel",
            active.map(QmlValue::Object).unwrap_or(QmlValue::Null),
        );
    }
    destroy_stale_objects(engine, &mut state.wm.toplevel_objs, &win_keys);
}
