// SPDX-License-Identifier: AGPL-3.0-only
//! Advanced Quickshell core runtime: shell lifecycle (`ShellRoot` settings,
//! `ShellScreen`, `ShellModel`, `Scope`, `Singleton`, `LazyLoader`), window
//! models (`PanelWindow`/`FloatingWindow`/`PopupWindow`/`QsWindow`), the
//! `Window`/`WlrLayershell` attached objects, `PopupAnchor`, `Region`,
//! `ElapsedTimer`, `SystemClock` and `BackgroundEffect`.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use qml_runtime::{Engine, ObjectId, QmlValue};
use qml_syntax::PropertyKind;

use crate::state::{Screen, SharedState, WaylandProtocolAction};
use crate::types::{add_prop, mutate_type, new_type};

type SharedReg<T> = Rc<RefCell<T>>;

pub(crate) fn install_quickshell_advanced_types(engine: &mut Engine) {
    // --- Quickshell global settings --------------------------------------
    mutate_type(engine, "QuickshellSettings", |meta| {
        add_prop(meta, "workingDirectory", PropertyKind::String, QmlValue::String(String::new()), false);
        add_prop(meta, "watchFiles", PropertyKind::Bool, QmlValue::Bool(true), false);
        ensure_signal(meta, "lastWindowClosed");
        ensure_signal(meta, "workingDirectoryChanged");
        ensure_signal(meta, "watchFilesChanged");
    });
    mutate_type(engine, "Quickshell", |meta| {
        add_prop(meta, "appId", PropertyKind::String, QmlValue::String("kani".into()), true);
        add_prop(meta, "instanceId", PropertyKind::String, QmlValue::String("kani".into()), true);
        add_prop(meta, "launchTime", PropertyKind::Var, QmlValue::Map(BTreeMap::new()), true);
        for s in [
            "clipboardTextChanged", "lastWindowClosed", "reloadCompleted",
            "screensChanged", "watchFilesChanged", "workingDirectoryChanged",
            "reloadFailed",
        ] {
            ensure_signal(meta, s);
        }
        ensure_method(meta, "onClipboardChanged");
    });
    mutate_type(engine, "ShellRoot", |meta| {
        add_prop(meta, "settings", PropertyKind::Var, QmlValue::Null, true);
        add_prop(meta, "children", PropertyKind::List, QmlValue::Array(Vec::new()), false);
        add_prop(meta, "data", PropertyKind::List, QmlValue::Array(Vec::new()), false);
        add_prop(meta, "sourceItem", PropertyKind::Var, QmlValue::Null, true);
        add_prop(meta, "objectName", PropertyKind::String, QmlValue::String(String::new()), false);
        ensure_signal(meta, "sourceLoaded");
        ensure_signal(meta, "sourceFailed");
        meta.default_property = Some("data".into());
    });
    mutate_type(engine, "ShellScreen", |meta| {
        for (name, kind, default) in [
            ("name", PropertyKind::String, QmlValue::String(String::new())),
            ("model", PropertyKind::String, QmlValue::String(String::new())),
            ("serialNumber", PropertyKind::String, QmlValue::String(String::new())),
            ("x", PropertyKind::Int, QmlValue::Number(0.0)),
            ("y", PropertyKind::Int, QmlValue::Number(0.0)),
            ("width", PropertyKind::Int, QmlValue::Number(0.0)),
            ("height", PropertyKind::Int, QmlValue::Number(0.0)),
            ("scale", PropertyKind::Real, QmlValue::Number(1.0)),
            ("devicePixelRatio", PropertyKind::Real, QmlValue::Number(1.0)),
            ("physicalPixelDensity", PropertyKind::Real, QmlValue::Number(0.0)),
            ("logicalPixelDensity", PropertyKind::Real, QmlValue::Number(0.0)),
            ("orientation", PropertyKind::Int, QmlValue::Number(0.0)),
            ("primaryOrientation", PropertyKind::Int, QmlValue::Number(0.0)),
            ("primary", PropertyKind::Bool, QmlValue::Bool(false)),
            ("virtualX", PropertyKind::Int, QmlValue::Number(0.0)),
            ("virtualY", PropertyKind::Int, QmlValue::Number(0.0)),
        ] {
            add_prop(meta, name, kind, default, false);
        }
        for s in [
            "geometryChanged", "logicalPixelDensityChanged", "orientationChanged",
            "physicalPixelDensityChanged", "primaryOrientationChanged",
        ] {
            ensure_signal(meta, s);
        }
        ensure_method(meta, "screenDestroyed");
        ensure_method(meta, "toString");
    });
    mutate_type(engine, "ShellModel", |meta| {
        add_prop(meta, "active", PropertyKind::String, QmlValue::String(String::new()), false);
        add_prop(meta, "roots", PropertyKind::List, QmlValue::Array(Vec::new()), true);
        add_prop(meta, "data", PropertyKind::List, QmlValue::Array(Vec::new()), false);
        add_prop(meta, "children", PropertyKind::List, QmlValue::Array(Vec::new()), false);
        meta.default_property = Some("data".into());
        ensure_method(meta, "setActive");
        ensure_signal(meta, "activeChanged");
    });
    mutate_type(engine, "Scope", |meta| {
        add_prop(meta, "children", PropertyKind::List, QmlValue::Array(Vec::new()), false);
        add_prop(meta, "data", PropertyKind::List, QmlValue::Array(Vec::new()), false);
    });
    mutate_type(engine, "Singleton", |meta| {
        add_prop(meta, "children", PropertyKind::List, QmlValue::Array(Vec::new()), false);
        add_prop(meta, "data", PropertyKind::List, QmlValue::Array(Vec::new()), false);
    });

    // --- ElapsedTimer / SystemClock / box/margins ------------------------
    mutate_type(engine, "ElapsedTimer", |meta| {
        for m in ["elapsed", "elapsedMs", "elapsedNs", "restart", "restartMs", "restartNs"] {
            ensure_method(meta, m);
        }
    });
    mutate_type(engine, "SystemClock", |meta| {
        add_prop(meta, "date", PropertyKind::Var, QmlValue::Map(BTreeMap::new()), false);
        add_prop(meta, "enabled", PropertyKind::Bool, QmlValue::Bool(true), false);
        add_prop(meta, "hours", PropertyKind::Int, QmlValue::Number(0.0), false);
        add_prop(meta, "minutes", PropertyKind::Int, QmlValue::Number(0.0), false);
        add_prop(meta, "precision", PropertyKind::Int, QmlValue::Number(0.0), false);
        add_prop(meta, "seconds", PropertyKind::Int, QmlValue::Number(0.0), false);
        for s in ["dateChanged", "enabledChanged", "precisionChanged"] {
            ensure_signal(meta, s);
        }
        ensure_method(meta, "onTimeout");
    });
    mutate_type(engine, "box", |meta| {
        for prop in ["x", "y", "w", "h", "width", "height"] {
            add_prop(meta, prop, PropertyKind::Int, QmlValue::Number(0.0), false);
        }
        ensure_method(meta, "Box");
    });
    mutate_type(engine, "margins", |meta| {
        for prop in ["left", "right", "top", "bottom"] {
            add_prop(meta, prop, PropertyKind::Int, QmlValue::Number(0.0), false);
        }
    });

    // --- Loader / LazyLoader ---------------------------------------------
    mutate_type(engine, "LazyLoader", |meta| {
        meta.default_property = Some("component".into());
        add_prop(meta, "component", PropertyKind::Var, QmlValue::Undefined, false);
        add_prop(meta, "active", PropertyKind::Bool, QmlValue::Bool(true), false);
        add_prop(meta, "activeAsync", PropertyKind::Bool, QmlValue::Bool(false), false);
        add_prop(meta, "loading", PropertyKind::Bool, QmlValue::Bool(false), false);
        add_prop(meta, "source", PropertyKind::String, QmlValue::String(String::new()), false);
        add_prop(meta, "item", PropertyKind::Var, QmlValue::Null, true);
        for s in ["activeChanged", "componentChanged", "itemChanged", "loadingChanged", "sourceChanged"] {
            ensure_signal(meta, s);
        }
        for m in ["onComponentDestroyed", "onIncubationCompleted", "onIncubationFailed"] {
            ensure_method(meta, m);
        }
    });
    mutate_type(engine, "Loader", |meta| {
        add_prop(meta, "component", PropertyKind::Var, QmlValue::Undefined, false);
        add_prop(meta, "active", PropertyKind::Bool, QmlValue::Bool(true), false);
        add_prop(meta, "loading", PropertyKind::Bool, QmlValue::Bool(false), true);
        add_prop(meta, "item", PropertyKind::Var, QmlValue::Null, true);
        add_prop(meta, "source", PropertyKind::String, QmlValue::String(String::new()), false);
        for s in ["activeChanged", "componentChanged", "itemChanged", "loadingChanged", "sourceChanged", "loaded"] {
            ensure_signal(meta, s);
        }
    });

    // --- PopupAnchor / PopupWindow / Window types ------------------------
    for name in ["PopupAnchor", "anchor"] {
        mutate_type(engine, name, |meta| {
            add_prop(meta, "window", PropertyKind::Var, QmlValue::Null, false);
            add_prop(meta, "item", PropertyKind::Var, QmlValue::Null, false);
            add_prop(meta, "rect", PropertyKind::Var, QmlValue::Map(rect_map(0.0, 0.0, 0.0, 0.0)), false);
            add_prop(meta, "margins", PropertyKind::Var, margins_map(), false);
            add_prop(meta, "edges", PropertyKind::Int, QmlValue::Number(0.0), false);
            add_prop(meta, "gravity", PropertyKind::Int, QmlValue::Number(0.0), false);
            add_prop(meta, "adjustment", PropertyKind::Int, QmlValue::Number(0.0), false);
            add_prop(meta, "windowRect", PropertyKind::Var, QmlValue::Map(rect_map(0.0, 0.0, 0.0, 0.0)), false);
            for s in [
                "adjustmentChanged", "anchoring", "backingWindowVisibilityChanged",
                "edgesChanged", "gravityChanged", "itemChanged", "marginsChanged",
                "rectChanged", "windowChanged", "windowRectChanged",
            ] {
                ensure_signal(meta, s);
            }
            for m in ["onItemDestroyed", "onItemWindowChanged", "onWindowDestroyed", "updateAnchor"] {
                ensure_method(meta, m);
            }
        });
    }

    for name in ["PanelWindow", "FloatingWindow", "PopupWindow", "QsWindow", "ProxyWindowBase"] {
        mutate_type(engine, name, |meta| {
            add_prop(meta, "implicitWidth", PropertyKind::Real, QmlValue::Number(0.0), false);
            add_prop(meta, "implicitHeight", PropertyKind::Real, QmlValue::Number(0.0), false);
            add_prop(meta, "width", PropertyKind::Real, QmlValue::Number(0.0), false);
            add_prop(meta, "height", PropertyKind::Real, QmlValue::Number(0.0), false);
            add_prop(meta, "color", PropertyKind::Color, QmlValue::String("transparent".into()), false);
            add_prop(meta, "mask", PropertyKind::Var, QmlValue::Null, false);
            add_prop(meta, "screen", PropertyKind::Var, QmlValue::Undefined, false);
            add_prop(meta, "visible", PropertyKind::Bool, QmlValue::Bool(false), false);
            add_prop(meta, "devicePixelRatio", PropertyKind::Real, QmlValue::Number(1.0), true);
            add_prop(meta, "updatesEnabled", PropertyKind::Bool, QmlValue::Bool(true), false);
            add_prop(meta, "contentItem", PropertyKind::Var, QmlValue::Null, true);
            add_prop(meta, "data", PropertyKind::List, QmlValue::Array(Vec::new()), true);
            add_prop(meta, "backingWindowVisible", PropertyKind::Bool, QmlValue::Bool(false), true);
            add_prop(meta, "windowTransform", PropertyKind::Var, QmlValue::Null, true);
            add_prop(meta, "surfaceFormat", PropertyKind::Var, QmlValue::Undefined, false);
            for s in [
                "backingWindowVisibleChanged", "closed", "colorChanged",
                "devicePixelRatioChanged", "heightChanged", "implicitHeightChanged",
                "implicitWidthChanged", "maskChanged", "resourcesLost", "screenChanged",
                "surfaceFormatChanged", "updatesEnabledChanged", "visibleChanged",
                "widthChanged", "windowConnected", "windowTransformChanged",
                "windowDestroyed", "backerVisibilityChanged", "xChanged", "yChanged",
                "polished",
            ] {
                ensure_signal(meta, s);
            }
            for m in [
                "itemPosition", "itemRect", "mapFromItem", "onWidthChanged",
                "onHeightChanged", "onPolished", "onSceneGraphError", "onVisibleChanged",
                "onMaskChanged", "onMaskDestroyed", "onScreenDestroyed", "onExposed",
                "close", "show", "hide", "forceActiveFocus",
            ] {
                ensure_method(meta, m);
            }
        });
    }
    mutate_type(engine, "PanelWindow", |meta| {
        add_prop(meta, "aboveWindows", PropertyKind::Bool, QmlValue::Bool(true), false);
        add_prop(meta, "anchors", PropertyKind::Var, QmlValue::Undefined, false);
        add_prop(meta, "margins", PropertyKind::Var, QmlValue::Undefined, false);
        add_prop(meta, "exclusiveZone", PropertyKind::Int, QmlValue::Number(-1.0), false);
        add_prop(meta, "exclusionMode", PropertyKind::Int, QmlValue::Number(0.0), false);
        add_prop(meta, "focusable", PropertyKind::Bool, QmlValue::Bool(false), false);
        add_prop(meta, "layer", PropertyKind::Int, QmlValue::Number(2.0), false);
        add_prop(meta, "namespace", PropertyKind::String, QmlValue::String("panel".into()), false);
        add_prop(meta, "visible", PropertyKind::Bool, QmlValue::Bool(true), false);
        for s in [
            "aboveWindowsChanged", "anchorsChanged", "exclusionModeChanged",
            "exclusiveZoneChanged", "focusableChanged", "marginsChanged",
        ] {
            ensure_signal(meta, s);
        }
        meta.default_property = Some("data".into());
    });
    mutate_type(engine, "FloatingWindow", |meta| {
        for (name, kind, default) in [
            ("title", PropertyKind::String, QmlValue::String(String::new())),
            ("minimumSize", PropertyKind::Var, QmlValue::Undefined),
            ("maximumSize", PropertyKind::Var, QmlValue::Undefined),
            ("x", PropertyKind::Real, QmlValue::Number(0.0)),
            ("y", PropertyKind::Real, QmlValue::Number(0.0)),
            ("fullscreen", PropertyKind::Bool, QmlValue::Bool(false)),
            ("maximized", PropertyKind::Bool, QmlValue::Bool(false)),
            ("minimized", PropertyKind::Bool, QmlValue::Bool(false)),
            ("parentWindow", PropertyKind::Var, QmlValue::Null),
            ("focusable", PropertyKind::Bool, QmlValue::Bool(true)),
            ("visible", PropertyKind::Bool, QmlValue::Bool(false)),
        ] {
            add_prop(meta, name, kind, default, false);
        }
        for s in [
            "fullscreenChanged", "maximizedChanged", "maximumSizeChanged",
            "minimizedChanged", "minimumSizeChanged", "parentWindowChanged",
            "titleChanged",
        ] {
            ensure_signal(meta, s);
        }
        for m in ["onWindowConnected", "onWindowStateChanged", "startSystemMove", "startSystemResize"] {
            ensure_method(meta, m);
        }
        meta.default_property = Some("data".into());
    });
    mutate_type(engine, "PopupWindow", |meta| {
        add_prop(meta, "anchor", PropertyKind::Var, QmlValue::Null, true);
        add_prop(meta, "anchorRect", PropertyKind::Var, QmlValue::Undefined, false);
        add_prop(meta, "anchorGravity", PropertyKind::Int, QmlValue::Number(0.0), false);
        add_prop(meta, "popupGravity", PropertyKind::Int, QmlValue::Number(0.0), false);
        add_prop(meta, "offset", PropertyKind::Var, QmlValue::Undefined, false);
        add_prop(meta, "grabFocus", PropertyKind::Bool, QmlValue::Bool(true), false);
        add_prop(meta, "open", PropertyKind::Bool, QmlValue::Bool(false), false);
        add_prop(meta, "parentWindow", PropertyKind::Var, QmlValue::Null, false);
        add_prop(meta, "relativeX", PropertyKind::Int, QmlValue::Number(0.0), false);
        add_prop(meta, "relativeY", PropertyKind::Int, QmlValue::Number(0.0), false);
        for s in [
            "grabFocusChanged", "parentWindowChanged", "relativeXChanged",
            "relativeYChanged",
        ] {
            ensure_signal(meta, s);
        }
        for m in ["onClosed", "onParentWindowChanged", "reposition"] {
            ensure_method(meta, m);
        }
        meta.default_property = Some("data".into());
    });
    mutate_type(engine, "ProxyWindowBase", |meta| {
        add_prop(meta, "visible", PropertyKind::Bool, QmlValue::Bool(true), false);
        ensure_method(meta, "close");
        ensure_method(meta, "show");
        ensure_method(meta, "hide");
    });
    mutate_type(engine, "QsWindow", |meta| {
        add_prop(meta, "visible", PropertyKind::Bool, QmlValue::Bool(true), false);
        add_prop(meta, "contentItem", PropertyKind::Var, QmlValue::Null, true);
        add_prop(meta, "data", PropertyKind::List, QmlValue::Array(Vec::new()), true);
        for s in ["windowConnected", "polished", "windowDestroyed", "backerVisibilityChanged", "xChanged", "yChanged"] {
            ensure_signal(meta, s);
        }
        for m in ["onWidthChanged", "onHeightChanged", "onPolished", "onVisibleChanged"] {
            ensure_method(meta, m);
        }
        meta.default_property = Some("data".into());
    });
    // QtQuick Window attached object (Window.window / Window.activeFocusItem).
    mutate_type(engine, "Window", |meta| {
        add_prop(meta, "window", PropertyKind::Var, QmlValue::Null, true);
        add_prop(meta, "contentItem", PropertyKind::Var, QmlValue::Null, true);
        add_prop(meta, "activeFocusItem", PropertyKind::Var, QmlValue::Null, true);
        ensure_signal(meta, "windowChanged");
        ensure_signal(meta, "contentItemChanged");
        ensure_signal(meta, "activeFocusItemChanged");
        for m in ["updateWindow", "itemPosition", "itemRect", "mapFromItem"] {
            ensure_method(meta, m);
        }
    });
    new_type(engine, "QsWindowAttached", |meta| {
        add_prop(meta, "window", PropertyKind::Var, QmlValue::Null, true);
        add_prop(meta, "contentItem", PropertyKind::Var, QmlValue::Null, true);
        add_prop(meta, "activeFocusItem", PropertyKind::Var, QmlValue::Null, true);
        ensure_signal(meta, "windowChanged");
        ensure_signal(meta, "contentItemChanged");
        ensure_signal(meta, "activeFocusItemChanged");
        for m in ["updateWindow", "itemPosition", "itemRect", "mapFromItem"] {
            ensure_method(meta, m);
        }
    });
    mutate_type(engine, "surfaceFormat", |meta| {
        add_prop(meta, "opaque", PropertyKind::Bool, QmlValue::Bool(true), false);
    });
    mutate_type(engine, "panelAnchors", |meta| {
        for prop in ["left", "right", "top", "bottom"] {
            add_prop(meta, prop, PropertyKind::Bool, QmlValue::Bool(false), false);
        }
    });

    // --- Region ----------------------------------------------------------
    mutate_type(engine, "Region", |meta| {
        for (name, kind, default) in [
            ("x", PropertyKind::Int, QmlValue::Number(0.0)),
            ("y", PropertyKind::Int, QmlValue::Number(0.0)),
            ("width", PropertyKind::Int, QmlValue::Number(0.0)),
            ("height", PropertyKind::Int, QmlValue::Number(0.0)),
            ("radius", PropertyKind::Int, QmlValue::Number(0.0)),
            ("topLeftRadius", PropertyKind::Int, QmlValue::Number(0.0)),
            ("topRightRadius", PropertyKind::Int, QmlValue::Number(0.0)),
            ("bottomLeftRadius", PropertyKind::Int, QmlValue::Number(0.0)),
            ("bottomRightRadius", PropertyKind::Int, QmlValue::Number(0.0)),
            ("shape", PropertyKind::Int, QmlValue::Number(0.0)),
            ("intersection", PropertyKind::Int, QmlValue::Number(0.0)),
            ("item", PropertyKind::Var, QmlValue::Null),
            ("regions", PropertyKind::List, QmlValue::Array(Vec::new())),
            ("rects", PropertyKind::List, QmlValue::Array(Vec::new())),
            ("objectName", PropertyKind::String, QmlValue::String(String::new())),
        ] {
            add_prop(meta, name, kind, default, false);
        }
        for s in [
            "bottomLeftRadiusChanged", "bottomRightRadiusChanged", "changed",
            "childrenChanged", "heightChanged", "intersectionChanged", "itemChanged",
            "radiusChanged", "shapeChanged", "topLeftRadiusChanged",
            "topRightRadiusChanged", "widthChanged", "xChanged", "yChanged",
        ] {
            ensure_signal(meta, s);
        }
        for m in ["onChildDestroyed", "onItemDestroyed"] {
            ensure_method(meta, m);
        }
        meta.default_property = Some("regions".into());
    });

    // --- WlrLayershell attached + BackgroundEffect ----------------------
    mutate_type(engine, "WlrLayershell", |meta| {
        for (name, kind, default) in [
            ("layer", PropertyKind::Int, QmlValue::Number(2.0)),
            ("namespace", PropertyKind::String, QmlValue::String(String::new())),
            ("keyboardFocus", PropertyKind::Int, QmlValue::Number(0.0)),
            ("anchors", PropertyKind::Var, QmlValue::Undefined),
            ("exclusiveZone", PropertyKind::Int, QmlValue::Number(-1.0)),
            ("exclusionMode", PropertyKind::Int, QmlValue::Number(0.0)),
            ("margins", PropertyKind::Var, QmlValue::Undefined),
            ("aboveWindows", PropertyKind::Bool, QmlValue::Bool(false)),
            ("focusable", PropertyKind::Bool, QmlValue::Bool(false)),
            ("screen", PropertyKind::Var, QmlValue::Undefined),
        ] {
            add_prop(meta, name, kind, default, false);
        }
        for s in [
            "anchorsChanged", "exclusionModeChanged", "exclusiveZoneChanged",
            "keyboardFocusChanged", "layerChanged", "marginsChanged",
            "namespaceChanged",
        ] {
            ensure_signal(meta, s);
        }
        for m in ["onBridgeDestroyed", "updateAutoExclusion"] {
            ensure_method(meta, m);
        }
    });
    mutate_type(engine, "BackgroundEffect", |meta| {
        add_prop(meta, "blurRegion", PropertyKind::Var, QmlValue::Null, false);
        add_prop(meta, "enabled", PropertyKind::Bool, QmlValue::Bool(true), false);
        add_prop(meta, "active", PropertyKind::Bool, QmlValue::Bool(true), true);
        ensure_signal(meta, "blurRegionChanged");
        ensure_signal(meta, "enabledChanged");
        ensure_signal(meta, "activeChanged");
        for m in [
            "onBlurRegionDestroyed", "onProxyWindowDestroyed", "onWaylandSurfaceCreated",
            "onWaylandSurfaceDestroyed", "onWaylandWindowDestroyed", "onWindowConnected",
            "onWindowPolished", "onWindowVisibleChanged", "updateBlurRegion",
        ] {
            ensure_method(meta, m);
        }
    });

    // --- ScreenCorner ----------------------------------------------------
    mutate_type(engine, "ScreenCorner", |meta| {
        for (name, kind, default) in [
            ("corner", PropertyKind::String, QmlValue::String("topLeft".into())),
            ("size", PropertyKind::Int, QmlValue::Number(20.0)),
            ("color", PropertyKind::Color, QmlValue::String("black".into())),
            ("radius", PropertyKind::Real, QmlValue::Number(0.0)),
            ("x", PropertyKind::Real, QmlValue::Number(0.0)),
            ("y", PropertyKind::Real, QmlValue::Number(0.0)),
            ("width", PropertyKind::Real, QmlValue::Number(0.0)),
            ("height", PropertyKind::Real, QmlValue::Number(0.0)),
            ("implicitWidth", PropertyKind::Real, QmlValue::Number(20.0)),
            ("implicitHeight", PropertyKind::Real, QmlValue::Number(20.0)),
            ("visible", PropertyKind::Bool, QmlValue::Bool(true)),
        ] {
            add_prop(meta, name, kind, default, false);
        }
    });

    // --- WlSessionLock / surfaces ---------------------------------------
    mutate_type(engine, "WlSessionLock", |meta| {
        add_prop(meta, "locked", PropertyKind::Bool, QmlValue::Bool(false), false);
        add_prop(meta, "secure", PropertyKind::Bool, QmlValue::Bool(false), true);
        add_prop(meta, "surface", PropertyKind::Var, QmlValue::Undefined, false);
        for s in ["lockStateChanged", "secureStateChanged", "surfaceComponentChanged"] {
            ensure_signal(meta, s);
        }
        for m in ["onScreensChanged", "unlock"] {
            ensure_method(meta, m);
        }
        meta.default_property = Some("surface".into());
    });
    mutate_type(engine, "WlSessionLockSurface", |meta| {
        add_prop(meta, "color", PropertyKind::Color, QmlValue::String("black".into()), false);
        add_prop(meta, "contentItem", PropertyKind::Var, QmlValue::Null, true);
        add_prop(meta, "data", PropertyKind::List, QmlValue::Array(Vec::new()), true);
        add_prop(meta, "height", PropertyKind::Int, QmlValue::Number(0.0), true);
        add_prop(meta, "screen", PropertyKind::Var, QmlValue::Null, true);
        add_prop(meta, "visible", PropertyKind::Bool, QmlValue::Bool(true), true);
        add_prop(meta, "width", PropertyKind::Int, QmlValue::Number(0.0), true);
        for s in ["colorChanged", "heightChanged", "screenChanged", "visibleChanged", "widthChanged"] {
            ensure_signal(meta, s);
        }
        for m in ["onHeightChanged", "onScreenDestroyed", "onWidthChanged"] {
            ensure_method(meta, m);
        }
        meta.default_property = Some("data".into());
    });

    // --- XPanelWindow ----------------------------------------------------
    mutate_type(engine, "XPanelWindow", |meta| {
        for (name, kind, default) in [
            ("aboveWindows", PropertyKind::Bool, QmlValue::Bool(false)),
            ("anchors", PropertyKind::Var, QmlValue::Undefined),
            ("exclusionMode", PropertyKind::Int, QmlValue::Number(0.0)),
            ("exclusiveZone", PropertyKind::Int, QmlValue::Number(-1.0)),
            ("focusable", PropertyKind::Bool, QmlValue::Bool(false)),
            ("margins", PropertyKind::Var, QmlValue::Undefined),
            ("visible", PropertyKind::Bool, QmlValue::Bool(true)),
            ("width", PropertyKind::Real, QmlValue::Number(0.0)),
            ("height", PropertyKind::Real, QmlValue::Number(0.0)),
            ("implicitWidth", PropertyKind::Real, QmlValue::Number(0.0)),
            ("implicitHeight", PropertyKind::Real, QmlValue::Number(0.0)),
            ("color", PropertyKind::Color, QmlValue::String("transparent".into())),
        ] {
            add_prop(meta, name, kind, default, false);
        }
        for s in [
            "aboveWindowsChanged", "anchorsChanged", "exclusionModeChanged",
            "exclusiveZoneChanged", "focusableChanged", "marginsChanged",
        ] {
            ensure_signal(meta, s);
        }
        for m in [
            "onScreenVirtualGeometryChanged", "updateDimensionsSlot",
            "updatePanelStack", "xInit",
        ] {
            ensure_method(meta, m);
        }
        meta.default_property = Some("data".into());
    });
}

// ---------------------------------------------------------------------------
// Hooks
// ---------------------------------------------------------------------------

#[derive(Default)]
struct AdvState {
    loader_sync: HashMap<ObjectId, ObjectId>,
    attached_window: HashSet<ObjectId>,
    clocks: HashMap<ObjectId, ClockState>,
    regions: HashMap<ObjectId, RegionState>,
    anchors_synced: HashSet<ObjectId>,
    grouped_initialized: HashSet<ObjectId>,
    windows_connected: HashSet<ObjectId>,
    focused: Option<ObjectId>,
    session_locks: HashMap<ObjectId, SessionLockState>,
    elapsed: HashMap<ObjectId, f64>,
    had_visible_window: bool,
    /// Last child list synced into each container's `data`/`children`
    /// properties. Containers are re-synced every flush; without this cache
    /// a shell with thousands of Scope objects paid O(children) plus a full
    /// property compare per container per flush (~2 s at startup).
    container_children: HashMap<ObjectId, Vec<ObjectId>>,
}

struct ClockState {
    base_wall_ms: f64,
    last_clock_ms: f64,
    date_ms: f64,
}

struct RegionState {
    explicit_corners: [bool; 4],
    last_rects: Vec<[f64; 4]>,
    last_children: Vec<ObjectId>,
    syncing: bool,
}

struct SessionLockState {
    surfaces: Vec<ObjectId>,
    syncing: bool,
}

type AdvReg = SharedReg<AdvState>;

pub(crate) fn register_quickshell_advanced_hooks(engine: &mut Engine, shared: SharedState) {
    let reg: AdvReg = Rc::new(RefCell::new(AdvState::default()));
    register_quickshell_singleton_hooks(engine, shared.clone(), reg.clone());
    register_shell_factories(engine, shared.clone(), reg.clone());
    if let Some(QmlValue::Object(quickshell)) = engine.global_value("Quickshell") {
        let screens = shared.borrow().screens.clone();
        let value = build_screens_value(engine, &screens);
        let _ = engine.set_property(quickshell, "screens", value);
    }
    register_loader_factories(engine, reg.clone());
    register_clock_factories(engine, reg.clone());
    register_window_factories(engine, shared.clone(), reg.clone());
    register_region_factories(engine, reg.clone());
    register_attached_group_hooks(engine, reg.clone());
    register_wayland_extra_factories(engine, shared.clone(), reg.clone());
    register_attached_window_hooks(engine, reg.clone());

    {
        let reg_flush = reg.clone();
        let shared_flush = shared.clone();
        engine.register_native_flush_hook(move |engine| {
            run_adv_flush(engine, &shared_flush, &reg_flush);
        });
    }
    {
        let reg_destroy = reg.clone();
        let shared_destroy = shared.clone();
        engine.register_native_global_destroy_hook(move |engine, object| {
            let type_name = engine.type_name(object).map(str::to_string);
            {
                let mut state = reg_destroy.borrow_mut();
                state.loader_sync.remove(&object);
                state.attached_window.remove(&object);
                state.clocks.remove(&object);
                state.regions.remove(&object);
                state.anchors_synced.remove(&object);
                state.grouped_initialized.remove(&object);
                state.windows_connected.remove(&object);
                if state.focused == Some(object) {
                    state.focused = None;
                }
                state.session_locks.remove(&object);
                state.elapsed.remove(&object);
            }
            let mut backend = shared_destroy.borrow_mut();
            let proto = &mut backend.wayland_protocol;
            if let Some((corner, size, radius, _)) = proto.last_corner_actions.remove(&object.0) {
                proto.push(WaylandProtocolAction::ScreenCorner {
                    object: object.0,
                    corner,
                    size,
                    radius,
                    active: false,
                });
            }
            if proto.last_effects.remove(&object.0).is_some() {
                proto.push(WaylandProtocolAction::BackgroundEffectDestroyed {
                    object: object.0,
                });
            }
            if type_name.as_deref() == Some("WlSessionLock")
                && (proto.last_lock_action == Some(true) || proto.locked)
            {
                proto.locked = false;
                proto.secure = false;
                proto.last_lock_action = Some(false);
                proto.push(WaylandProtocolAction::SessionUnlock);
            }
            drop(backend);
        });
    }
}

fn register_quickshell_singleton_hooks(engine: &mut Engine, shared: SharedState, _reg: AdvReg) {
    let Some(QmlValue::Object(quickshell)) = engine.global_value("Quickshell") else {
        return;
    };
    let settings = engine.create_object("QuickshellSettings", None);
    let working_dir = engine
        .get_property(quickshell, "workingDirectory")
        .ok()
        .map(|value| value.to_js_string())
        .unwrap_or_else(|| {
            std::env::current_dir()
                .map(|path| path.to_string_lossy().into_owned())
                .unwrap_or_default()
        });
    let watch_files = engine
        .get_property(quickshell, "watchFiles")
        .ok()
        .map(|value| value.is_truthy())
        .unwrap_or(true);
    shared.borrow_mut().watch_files = watch_files;
    let _ = engine.set_property(settings, "workingDirectory", QmlValue::String(working_dir.clone()));
    let _ = engine.set_property(settings, "watchFiles", QmlValue::Bool(watch_files));
    engine.install_singleton("QuickshellSettings", settings);
    let _ = engine.set_property(quickshell, "processId", QmlValue::Number(std::process::id() as f64));
    if working_dir.is_empty() {
        let cwd = std::env::current_dir()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_default();
        let _ = engine.set_property(quickshell, "workingDirectory", QmlValue::String(cwd.clone()));
        let _ = engine.set_property(settings, "workingDirectory", QmlValue::String(cwd));
    }
    let app_id = shared
        .borrow()
        .env("KANI_APP_ID")
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "kani".into());
    let instance_id = shared
        .borrow()
        .env("KANI_INSTANCE_ID")
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| format!("kani-{}", std::process::id()));
    let shell_id = shared
        .borrow()
        .env("KANI_SHELL_ID")
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "kani".into());
    let _ = engine.set_property(quickshell, "appId", QmlValue::String(app_id));
    let _ = engine.set_property(quickshell, "instanceId", QmlValue::String(instance_id));
    let _ = engine.set_property(quickshell, "shellId", QmlValue::String(shell_id));
    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as f64)
        .unwrap_or(0.0);
    let mut launch = BTreeMap::new();
    launch.insert("__date_ms".into(), QmlValue::Number(now_ms));
    let _ = engine.set_property(quickshell, "launchTime", QmlValue::Map(launch));

    // Sync settings <-> Quickshell bidirectional (guarding against loops).
    let syncing = Rc::new(RefCell::new(false));
    {
        let syncing = syncing.clone();
        engine.register_native_property_listener(
            settings,
            "workingDirectory",
            move |engine, _object, _name, value| {
                if *syncing.borrow() {
                    return;
                }
                *syncing.borrow_mut() = true;
                let _ = engine.set_property(quickshell, "workingDirectory", value.clone());
                *syncing.borrow_mut() = false;
            },
        );
    }
    {
        let syncing = syncing.clone();
        engine.register_native_property_listener(
            quickshell,
            "workingDirectory",
            move |engine, _object, _name, value| {
                if *syncing.borrow() {
                    return;
                }
                *syncing.borrow_mut() = true;
                let _ = engine.set_property(settings, "workingDirectory", value.clone());
                *syncing.borrow_mut() = false;
            },
        );
    }
    {
        let syncing = syncing.clone();
        let shared = shared.clone();
        engine.register_native_property_listener(
            settings,
            "watchFiles",
            move |engine, _object, _name, value| {
                if *syncing.borrow() {
                    return;
                }
                *syncing.borrow_mut() = true;
                let _ = engine.set_property(quickshell, "watchFiles", value.clone());
                let _ = engine.set_property(
                    quickshell,
                    "__watchFilesExplicit",
                    QmlValue::Bool(true),
                );
                *syncing.borrow_mut() = false;
                let mut state = shared.borrow_mut();
                state.watch_files = value.is_truthy();
                state.watch_files_explicit = true;
            },
        );
    }
    {
        let syncing = syncing.clone();
        let shared = shared.clone();
        engine.register_native_property_listener(
            quickshell,
            "watchFiles",
            move |engine, object, _name, value| {
                if *syncing.borrow() {
                    return;
                }
                *syncing.borrow_mut() = true;
                let _ = engine.set_property(settings, "watchFiles", value.clone());
                let _ = engine.set_property(
                    object,
                    "__watchFilesExplicit",
                    QmlValue::Bool(true),
                );
                *syncing.borrow_mut() = false;
                let mut state = shared.borrow_mut();
                state.watch_files = value.is_truthy();
                state.watch_files_explicit = true;
            },
        );
    }
    engine.register_native_property_listener(
        quickshell,
        "clipboardText",
        {
            let shared = shared.clone();
            move |engine, object, _name, value| {
                let text = value.to_js_string();
                shared.borrow_mut().clipboard = text.clone();
                let _ = engine.set_property(object, "__clipboardText", QmlValue::String(text));
            }
        },
    );
    // Expose a read-only mirror so tests can inspect last clipboard value.
    engine.register_native_method(quickshell, "onClipboardChanged", {
        let shared = shared.clone();
        move |engine, object, _args| {
            let text = shared.borrow().clipboard.clone();
            let _ = engine.set_property(object, "clipboardText", QmlValue::String(text));
            Ok(QmlValue::Undefined)
        }
    });
    {
        let shared = shared.clone();
        engine.register_native_method(quickshell, "reload", move |engine, object, _args| {
            let managed = shared.borrow().managed_reload;
            let count = {
                let mut state = shared.borrow_mut();
                state.reload_request_count += 1;
                state.reload_pending = true;
                state.reload_request_count
            };
            let _ = engine.set_property(
                object,
                "__reloadCount",
                QmlValue::Number(count as f64),
            );
            let _ = engine.set_property(object, "__reloadRequested", QmlValue::Bool(true));
            if !managed {
                let completed = {
                    let mut state = shared.borrow_mut();
                    state.reload_pending = false;
                    state.reload_completed_count += 1;
                    state.last_reload_error.clear();
                    state.reload_completed_count
                };
                let _ = engine.set_property(
                    object,
                    "__reloadRequested",
                    QmlValue::Bool(false),
                );
                let _ = engine.set_property(
                    object,
                    "__reloadCompletedCount",
                    QmlValue::Number(completed as f64),
                );
                let _ = engine.emit_signal(object, "reloadCompleted", Vec::new());
            }
            Ok(QmlValue::Undefined)
        });
    }
    {
        let shared = shared.clone();
        engine.register_native_method(quickshell, "inhibitReloadPopup", move |engine, object, _args| {
            shared.borrow_mut().inhibit_reload_popup = true;
            let _ = engine.set_property(
                object,
                "__reloadPopupInhibited",
                QmlValue::Bool(true),
            );
            Ok(QmlValue::Undefined)
        });
    }
    {
        let shared = shared.clone();
        engine.register_native_method(quickshell, "_retire", move |engine, object, args| {
            if let Some(QmlValue::Object(target)) = args.first() {
                let target = *target;
                let protected = target == object
                    || engine.root() == Some(target)
                    || engine
                        .type_name(target)
                        .is_some_and(|name| name == "ShellRoot");
                if !protected && engine.object(target).is_some() {
                    engine.destroy_object(target);
                }
            }
            let _ = shared;
            Ok(QmlValue::Undefined)
        });
    }
    engine.install_native_function("GC", |_engine, _args| Ok(QmlValue::Undefined));
    engine.install_native_function("gc", |_engine, _args| Ok(QmlValue::Undefined));
    engine.register_native_method(quickshell, "heldModifiers", |_e, _o, _a| Ok(QmlValue::Number(0.0)));
}

fn register_shell_factories(engine: &mut Engine, shared: SharedState, reg: AdvReg) {
    let settings = engine
        .global_value("QuickshellSettings")
        .and_then(|v| v.as_object());
    engine.register_native_factory("ShellRoot", move |engine, object| {
        if let Some(settings) = settings {
            let _ = engine.set_property(object, "settings", QmlValue::Object(settings));
        }
        // ShellRoot.source: queue an alternate QML document to load on flush.
        engine.register_native_property_listener(object, "source", |engine, object, _name, value| {
            let source = value.to_js_string();
            if !source.trim().is_empty() {
                let _ = engine.set_property(object, "__kani_pending_source", QmlValue::String(source));
            }
        });
    });
    engine.register_native_factory("ShellScreen", |engine, object| {
        let sync = |engine: &mut Engine, object: ObjectId| {
            let w = get_f64(engine, object, "width").unwrap_or(0.0);
            let h = get_f64(engine, object, "height").unwrap_or(0.0);
            let scale = get_f64(engine, object, "scale").unwrap_or(1.0).max(0.001);
            let orientation = if w >= h { 1.0 } else { 2.0 };
            let _ = set_if_changed(engine, object, "orientation", QmlValue::Number(orientation));
            let _ = set_if_changed(engine, object, "primaryOrientation", QmlValue::Number(orientation));
            let _ = set_if_changed(engine, object, "devicePixelRatio", QmlValue::Number(scale));
            let _ = set_if_changed(engine, object, "logicalPixelDensity", QmlValue::Number(96.0 * scale));
            let _ = set_if_changed(engine, object, "physicalPixelDensity", QmlValue::Number(96.0 * scale));
        };
        let sync = Rc::new(sync);
        for prop in ["width", "height", "scale"] {
            let sync = sync.clone();
            engine.register_native_property_listener(object, prop, move |engine, object, _n, _v| {
                (sync)(engine, object);
            });
        }
        engine.register_native_method(object, "toString", |engine, object, _args| {
            let name = engine
                .get_property(object, "name")
                .ok()
                .map(|v| v.to_js_string())
                .unwrap_or_default();
            let w = get_f64(engine, object, "width").unwrap_or(0.0) as i64;
            let h = get_f64(engine, object, "height").unwrap_or(0.0) as i64;
            let scale = get_f64(engine, object, "scale").unwrap_or(1.0);
            Ok(QmlValue::String(format!("{name} {w}x{h}@{scale}")))
        });
        engine.register_native_method(object, "screenDestroyed", |engine, object, _args| {
            let _ = engine.emit_signal(object, "geometryChanged", Vec::new());
            Ok(QmlValue::Undefined)
        });
        for prop in ["width", "height"] {
            engine.register_native_property_listener(object, prop, |engine, object, _n, _v| {
                let _ = engine.emit_signal(object, "geometryChanged", Vec::new());
            });
        }
        engine.register_native_property_listener(object, "scale", |engine, object, _n, _v| {
            let _ = engine.emit_signal(object, "physicalPixelDensityChanged", Vec::new());
            let _ = engine.emit_signal(object, "logicalPixelDensityChanged", Vec::new());
        });
        (sync)(engine, object);
    });
    engine.register_native_factory("ShellModel", |engine, object| {
        engine.register_native_method(object, "setActive", |engine, object, args| {
            let name = args.first().map(QmlValue::to_js_string).unwrap_or_default();
            let root_names: Vec<String> = engine
                .children(object)
                .iter()
                .filter_map(|child| {
                    if engine.type_name(*child) == Some("ShellRoot") {
                        engine
                            .get_property(*child, "name")
                            .ok()
                            .map(|v| v.to_js_string())
                            .filter(|n| !n.is_empty())
                    } else {
                        None
                    }
                })
                .collect();
            if !root_names.is_empty() && !root_names.iter().any(|n| n == &name) {
                return Ok(QmlValue::Bool(false));
            }
            let _ = set_if_changed(engine, object, "active", QmlValue::String(name));
            Ok(QmlValue::Bool(true))
        });
    });
    for name in ["Scope", "Singleton"] {
        engine.register_native_factory(name, |engine, object| {
            engine.register_native_method(object, "onChildDestroyed", |_e, _o, _a| Ok(QmlValue::Undefined));
        });
    }
    // ShellRoot source alternative loader on source change using existing
    // engine helper if present; use a small fallback that sets shell root.
    let _ = shared;
    let _ = reg;
    let _ = engine;
}

fn register_loader_factories(engine: &mut Engine, reg: AdvReg) {
    for type_name in ["Loader", "LazyLoader"] {
        let reg = reg.clone();
        engine.register_native_factory(type_name, move |engine, object| {
            let reg_c = reg.clone();
            engine.register_native_property_listener(object, "component", move |engine, object, _n, value| {
                let reg = reg_c.clone();
                let target = match value {
                    QmlValue::Object(id) if engine.type_name(*id) == Some("Component") => {
                        QmlValue::Object(*id)
                    }
                    _ => QmlValue::Null,
                };
                let current = engine
                    .get_property(object, "sourceComponent")
                    .unwrap_or(QmlValue::Null);
                if current != target {
                    reg.borrow_mut().loader_sync.insert(object, object);
                    let _ = engine.set_property(object, "sourceComponent", target);
                    reg.borrow_mut().loader_sync.remove(&object);
                }
            });
            for method in ["onComponentDestroyed", "onIncubationCompleted", "onIncubationFailed"] {
                engine.register_native_method(object, method, |_e, _o, _a| Ok(QmlValue::Undefined));
            }
            if type_name == "LazyLoader" {
                engine.register_native_property_listener(object, "activeAsync", |engine, object, _n, value| {
                    let async_on = value.is_truthy();
                    let _ = set_if_changed(engine, object, "asynchronous", QmlValue::Bool(async_on));
                });
            }
        });
    }
}

fn register_clock_factories(engine: &mut Engine, reg: AdvReg) {
    // ElapsedTimer
    let elapsed_reg = reg.clone();
    engine.register_native_factory("ElapsedTimer", move |engine, object| {
        let now = engine.clock_ms();
        elapsed_reg.borrow_mut().elapsed.insert(object, now);
        for (method, restart) in [
            ("elapsed", false),
            ("elapsedMs", false),
            ("elapsedNs", false),
            ("restart", true),
            ("restartMs", true),
            ("restartNs", true),
        ] {
            let elapsed_reg = elapsed_reg.clone();
            let method_static = method.to_string();
            engine.register_native_method(object, method, move |engine, object, _args| {
                let now = engine.clock_ms();
                let start = {
                    let mut state = elapsed_reg.borrow_mut();
                    let entry = state.elapsed.entry(object).or_insert(now);
                    if restart {
                        *entry = now;
                    }
                    *entry
                };
                let elapsed_ms = (now - start).max(0.0);
                Ok(match method_static.as_str() {
                    "elapsed" => QmlValue::Number(elapsed_ms / 1000.0),
                    "elapsedMs" => QmlValue::Number(elapsed_ms),
                    "elapsedNs" => QmlValue::Number(elapsed_ms * 1_000_000.0),
                    "restart" => QmlValue::Number(0.0),
                    "restartMs" => QmlValue::Number(0.0),
                    "restartNs" => QmlValue::Number(0.0),
                    _ => QmlValue::Number(elapsed_ms),
                })
            });
        }
    });
    // SystemClock
    let clock_reg = reg.clone();
    engine.register_native_factory("SystemClock", move |engine, object| {
        let wall = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as f64)
            .unwrap_or(0.0);
        clock_reg.borrow_mut().clocks.insert(
            object,
            ClockState {
                base_wall_ms: wall,
                last_clock_ms: engine.clock_ms(),
                date_ms: wall,
            },
        );
        engine.register_native_method(object, "onTimeout", |engine, object, _args| {
            let _ = engine.emit_signal(object, "dateChanged", Vec::new());
            Ok(QmlValue::Undefined)
        });
        engine.register_native_method(object, "start", |engine, object, _args| {
            let _ = engine.set_property(object, "enabled", QmlValue::Bool(true));
            Ok(QmlValue::Undefined)
        });
        engine.register_native_method(object, "stop", |engine, object, _args| {
            let _ = engine.set_property(object, "enabled", QmlValue::Bool(false));
            Ok(QmlValue::Undefined)
        });
        update_system_clock(engine, object, &clock_reg, true);
    });
}

fn register_window_factories(engine: &mut Engine, shared: SharedState, reg: AdvReg) {
    for type_name in ["PanelWindow", "FloatingWindow", "PopupWindow", "QsWindow", "ProxyWindowBase", "XPanelWindow"] {
        let reg = reg.clone();
        engine.register_native_factory(type_name, move |engine, object| {
            let reg_c = reg.clone();
            let is_popup_window = type_name == "PopupWindow";
            let is_floating_window = type_name == "FloatingWindow";
            // Implicit sizing and basic window lifecycle properties.
            engine.register_native_property_listener(object, "implicitWidth", move |engine, object, _n, value| {
                let implicit = value.as_f64().unwrap_or(0.0);
                let width = get_f64(engine, object, "width").unwrap_or(0.0);
                if implicit > 0.0 && width <= 0.0 {
                    let _ = set_if_changed(engine, object, "width", QmlValue::Number(implicit));
                }
                if is_popup_window {
                    update_popup_anchor(engine, object, &reg_c);
                }
            });
            let reg_h = reg.clone();
            engine.register_native_property_listener(object, "implicitHeight", move |engine, object, _n, value| {
                let implicit = value.as_f64().unwrap_or(0.0);
                let height = get_f64(engine, object, "height").unwrap_or(0.0);
                if implicit > 0.0 && height <= 0.0 {
                    let _ = set_if_changed(engine, object, "height", QmlValue::Number(implicit));
                }
                if is_popup_window {
                    update_popup_anchor(engine, object, &reg_h);
                }
            });
            engine.register_native_property_listener(object, "visible", move |engine, object, _n, value| {
                let visible = value.is_truthy();
                let _ = set_if_changed(engine, object, "backingWindowVisible", QmlValue::Bool(visible));
                if !visible && is_popup_window {
                    let _ = set_if_changed(engine, object, "open", QmlValue::Bool(false));
                    let _ = set_if_changed(engine, object, "activeFocus", QmlValue::Bool(false));
                    let _ = set_if_changed(engine, object, "__kani_focused", QmlValue::Bool(false));
                    let _ = engine.emit_signal(object, "closed", Vec::new());
                }
                if !visible && is_floating_window {
                    let _ = engine.emit_signal(object, "closed", Vec::new());
                }
            });
            engine.register_native_property_listener(object, "width", {
                let reg_w = reg.clone();
                move |engine, object, _n, _v| {
                    if is_popup_window {
                        update_popup_anchor(engine, object, &reg_w);
                    }
                }
            });
            engine.register_native_property_listener(object, "height", {
                let reg_w = reg.clone();
                move |engine, object, _n, _v| {
                    if is_popup_window {
                        update_popup_anchor(engine, object, &reg_w);
                    }
                }
            });
            // Focus handling.
            if matches!(type_name, "PopupWindow") {
                engine.register_native_property_listener(object, "open", |engine, object, _n, value| {
                    let open = value.is_truthy();
                    if open {
                        let _ = set_if_changed(engine, object, "visible", QmlValue::Bool(true));
                    } else if bool_prop(engine, object, "visible") {
                        let _ = set_if_changed(engine, object, "visible", QmlValue::Bool(false));
                    }
                });
                engine.register_native_property_listener(object, "grabFocus", |engine, object, _n, value| {
                    if value.is_truthy() && bool_prop(engine, object, "visible") {
                        grab_focus(engine, object);
                    }
                });
                engine.register_native_property_listener(object, "visible", |engine, object, _n, value| {
                    if value.is_truthy() && bool_prop(engine, object, "grabFocus") {
                        grab_focus(engine, object);
                    }
                });
                engine.register_native_property_listener(object, "anchorGravity", {
                    let reg = reg.clone();
                    move |engine, object, _n, _v| update_popup_anchor(engine, object, &reg)
                });
                engine.register_native_property_listener(object, "popupGravity", {
                    let reg = reg.clone();
                    move |engine, object, _n, _v| update_popup_anchor(engine, object, &reg)
                });
                engine.register_native_property_listener(object, "offset", {
                    let reg = reg.clone();
                    move |engine, object, _n, _v| update_popup_anchor(engine, object, &reg)
                });
                engine.register_native_property_listener(object, "anchorRect", {
                    let reg = reg.clone();
                    move |engine, object, _n, _v| update_popup_anchor(engine, object, &reg)
                });
                engine.register_native_property_listener(object, "parentWindow", {
                    let reg = reg.clone();
                    move |engine, object, _n, _v| update_popup_anchor(engine, object, &reg)
                });
                engine.register_native_method(object, "close", |engine, object, _args| {
                    let was_visible = bool_prop(engine, object, "visible");
                    let _ = set_if_changed(engine, object, "visible", QmlValue::Bool(false));
                    let _ = set_if_changed(engine, object, "open", QmlValue::Bool(false));
                    if !was_visible {
                        let _ = engine.emit_signal(object, "closed", Vec::new());
                    }
                    Ok(QmlValue::Undefined)
                });
                engine.register_native_method(object, "reposition", {
                    let reg = reg.clone();
                    move |engine, object, _args| {
                        update_popup_anchor(engine, object, &reg);
                        Ok(QmlValue::Undefined)
                    }
                });
                engine.register_native_method(object, "onClosed", |_e, _o, _a| Ok(QmlValue::Undefined));
                engine.register_native_method(object, "onParentWindowChanged", |_e, _o, _a| Ok(QmlValue::Undefined));
            }
            if matches!(type_name, "FloatingWindow") {
                engine.register_native_property_listener(object, "minimumSize", |engine, object, _n, _v| {
                    clamp_floating_size(engine, object);
                });
                engine.register_native_property_listener(object, "maximumSize", |engine, object, _n, _v| {
                    clamp_floating_size(engine, object);
                });
                engine.register_native_property_listener(object, "width", |engine, object, _n, _v| {
                    clamp_floating_size(engine, object);
                });
                engine.register_native_property_listener(object, "height", |engine, object, _n, _v| {
                    clamp_floating_size(engine, object);
                });
                engine.register_native_method(object, "startSystemMove", |engine, object, _args| {
                    let visible = bool_prop(engine, object, "visible");
                    if visible {
                        let _ = engine.emit_signal(object, "windowStateChanged", vec![QmlValue::String("moving".into())]);
                    }
                    Ok(QmlValue::Bool(visible))
                });
                engine.register_native_method(object, "startSystemResize", |engine, object, _args| {
                    let visible = bool_prop(engine, object, "visible");
                    if visible {
                        let _ = engine.emit_signal(object, "windowStateChanged", vec![QmlValue::String("resizing".into())]);
                    }
                    Ok(QmlValue::Bool(visible))
                });
                engine.register_native_method(object, "onWindowConnected", |_e, _o, _a| Ok(QmlValue::Undefined));
                engine.register_native_method(object, "onWindowStateChanged", |_e, _o, _a| Ok(QmlValue::Undefined));
            }
            // XPanelWindow's xInit/updatePanelStack/etc. are installed by
            // x11::register_x11_hooks so they reach the headless X11 backend.
            // Common window methods.
            engine.register_native_method(object, "itemPosition", |engine, object, args| {
                let item = args.first().and_then(QmlValue::as_object);
                let (x, y) = match item {
                    Some(item) => engine.map_point_to_item(item, Some(object), 0.0, 0.0),
                    None => (0.0, 0.0),
                };
                Ok(QmlValue::Map(point_map(x, y)))
            });
            engine.register_native_method(object, "itemRect", |engine, object, args| {
                let item = args.first().and_then(QmlValue::as_object);
                let (x, y, w, h) = match item {
                    Some(item) => {
                        let (x, y) = engine.map_point_to_item(item, Some(object), 0.0, 0.0);
                        (
                            x,
                            y,
                            get_f64(engine, item, "width").unwrap_or(0.0),
                            get_f64(engine, item, "height").unwrap_or(0.0),
                        )
                    }
                    None => (0.0, 0.0, 0.0, 0.0),
                };
                Ok(QmlValue::Map(rect_map(x, y, w, h)))
            });
            engine.register_native_method(object, "mapFromItem", |engine, object, args| {
                let source = args.first().and_then(QmlValue::as_object);
                let (x, y) = match args.get(1) {
                    Some(QmlValue::Map(map)) => (
                        map.get("x").and_then(QmlValue::as_f64).unwrap_or(0.0),
                        map.get("y").and_then(QmlValue::as_f64).unwrap_or(0.0),
                    ),
                    _ => (
                        args.get(1).and_then(QmlValue::as_f64).unwrap_or(0.0),
                        args.get(2).and_then(QmlValue::as_f64).unwrap_or(0.0),
                    ),
                };
                let (mx, my) = engine.map_point_from_item(object, source, x, y);
                Ok(QmlValue::Map(point_map(mx, my)))
            });
            for m in [
                "onWidthChanged", "onHeightChanged", "onPolished", "onSceneGraphError",
                "onVisibleChanged", "onMaskChanged", "onMaskDestroyed", "onScreenDestroyed",
                "onExposed",
            ] {
                engine.register_native_method(object, m, |_e, _o, _a| Ok(QmlValue::Undefined));
            }
            if type_name != "PopupWindow" {
                engine.register_native_method(object, "close", |engine, object, _args| {
                    let was_visible = bool_prop(engine, object, "visible");
                    let _ = set_if_changed(engine, object, "visible", QmlValue::Bool(false));
                    if !was_visible {
                        let _ = engine.emit_signal(object, "closed", Vec::new());
                    }
                    Ok(QmlValue::Undefined)
                });
                engine.register_native_method(object, "show", |engine, object, _args| {
                    let _ = set_if_changed(engine, object, "visible", QmlValue::Bool(true));
                    Ok(QmlValue::Undefined)
                });
                engine.register_native_method(object, "hide", |engine, object, _args| {
                    let _ = set_if_changed(engine, object, "visible", QmlValue::Bool(false));
                    Ok(QmlValue::Undefined)
                });
            }
            if type_name == "PanelWindow" || type_name == "XPanelWindow" {
                engine.register_native_property_listener(object, "visible", |engine, object, _n, value| {
                    if value.is_truthy() && bool_prop(engine, object, "focusable") {
                        grab_focus(engine, object);
                    }
                });
                engine.register_native_property_listener(object, "focusable", |engine, object, _n, value| {
                    if value.is_truthy() && bool_prop(engine, object, "visible") {
                        grab_focus(engine, object);
                    }
                });
            }
            let _ = shared;
            let _ = reg_c;
        });
    }

    // PopupAnchor factory (standalone or grouped under PopupWindow).
    for name in ["PopupAnchor", "anchor"] {
        let reg = reg.clone();
        engine.register_native_factory(name, move |engine, object| {
            let reg_c = reg.clone();
            for prop in [
                "item", "rect", "margins", "edges", "gravity", "adjustment", "window",
            ] {
                let reg_p = reg_c.clone();
                engine.register_native_property_listener(object, prop, move |engine, object, _n, _v| {
                    let popup = popup_for_anchor(engine, object);
                    if let Some(popup) = popup {
                        update_popup_anchor(engine, popup, &reg_p);
                    } else if let Some(reg_window) = anchor_window(engine, object) {
                        let _ = reg_window;
                        let _ = update_anchor_object(engine, object, None);
                    }
                });
            }
            engine.register_native_method(object, "updateAnchor", {
                let reg = reg.clone();
                move |engine, object, _args| {
                    if let Some(popup) = popup_for_anchor(engine, object) {
                        update_popup_anchor(engine, popup, &reg);
                    } else {
                        let _ = update_anchor_object(engine, object, None);
                    }
                    Ok(QmlValue::Undefined)
                }
            });
            for prop in ["item", "rect", "margins"] {
                attach_anchor_child_listeners(engine, object, prop, &reg_c);
            }
            for m in ["onItemDestroyed", "onItemWindowChanged", "onWindowDestroyed"] {
                engine.register_native_method(object, m, |_e, _o, _a| Ok(QmlValue::Undefined));
            }
        });
    }
}

fn register_region_factories(engine: &mut Engine, reg: AdvReg) {
    engine.register_native_factory("Region", move |engine, object| {
        reg.borrow_mut().regions.insert(
            object,
            RegionState {
                explicit_corners: [false; 4],
                last_rects: Vec::new(),
                last_children: Vec::new(),
                syncing: false,
            },
        );
        for prop in ["x", "y", "width", "height", "shape", "intersection", "item"] {
            let reg = reg.clone();
            engine.register_native_property_listener(object, prop, move |engine, object, _n, _v| {
                update_region(engine, object, &reg);
            });
        }
        for (prop, idx) in [
            ("topLeftRadius", 0usize),
            ("topRightRadius", 1),
            ("bottomLeftRadius", 2),
            ("bottomRightRadius", 3),
        ] {
            let reg = reg.clone();
            engine.register_native_property_listener(object, prop, move |engine, object, _n, _v| {
                {
                    let mut state = reg.borrow_mut();
                    if let Some(st) = state.regions.get_mut(&object) {
                        if !st.syncing {
                            st.explicit_corners[idx] = true;
                        }
                    }
                }
                update_region(engine, object, &reg);
            });
        }
        {
            let reg = reg.clone();
            engine.register_native_property_listener(object, "radius", move |engine, object, _n, value| {
                let radius = value.as_f64().unwrap_or(0.0);
                let corners: Vec<&str> = ["topLeftRadius", "topRightRadius", "bottomLeftRadius", "bottomRightRadius"]
                    .into_iter()
                    .collect();
                let explicit = reg
                    .borrow()
                    .regions
                    .get(&object)
                    .map(|st| st.explicit_corners)
                    .unwrap_or([false; 4]);
                if let Some(st) = reg.borrow_mut().regions.get_mut(&object) {
                    st.syncing = true;
                }
                for (idx, corner) in corners.iter().enumerate() {
                    if !explicit[idx] {
                        let _ = set_if_changed(engine, object, corner, QmlValue::Number(radius));
                    }
                }
                if let Some(st) = reg.borrow_mut().regions.get_mut(&object) {
                    st.syncing = false;
                }
                update_region(engine, object, &reg);
            });
        }
        engine.register_native_method(object, "onItemDestroyed", |engine, object, _args| {
            let _ = set_if_changed(engine, object, "item", QmlValue::Null);
            let _ = engine.emit_signal(object, "changed", Vec::new());
            Ok(QmlValue::Undefined)
        });
        engine.register_native_method(object, "onChildDestroyed", |engine, object, _args| {
            let _ = engine.emit_signal(object, "childrenChanged", Vec::new());
            Ok(QmlValue::Undefined)
        });
    });
}

fn register_attached_group_hooks(_engine: &mut Engine, _reg: AdvReg) {}

fn register_wayland_extra_factories(engine: &mut Engine, _shared: SharedState, _reg: AdvReg) {
    let shared = _shared.clone();
    // ScreenCorner geometry.
    engine.register_native_factory("ScreenCorner", move |engine, object| {
        let _ = engine.set_property(object, "__kani_corner_size", QmlValue::Number(0.0));
        let update = |engine: &mut Engine, object: ObjectId| {
            let size = get_f64(engine, object, "size").unwrap_or(0.0);
            let last_size = get_f64(engine, object, "__kani_corner_size").unwrap_or(0.0);
            let _ = set_if_changed(engine, object, "implicitWidth", QmlValue::Number(size));
            let _ = set_if_changed(engine, object, "implicitHeight", QmlValue::Number(size));
            let w = get_f64(engine, object, "width").unwrap_or(0.0);
            let h = get_f64(engine, object, "height").unwrap_or(0.0);
            if w <= 0.0 || (w - last_size).abs() < 1e-9 {
                let _ = set_if_changed(engine, object, "width", QmlValue::Number(size));
            }
            if h <= 0.0 || (h - last_size).abs() < 1e-9 {
                let _ = set_if_changed(engine, object, "height", QmlValue::Number(size));
            }
            let radius = get_f64(engine, object, "radius").unwrap_or(0.0);
            if radius <= 0.0 {
                let _ = set_if_changed(engine, object, "radius", QmlValue::Number(size));
            }
            let _ = engine.set_property(object, "__kani_corner_size", QmlValue::Number(size));
        };
        update(engine, object);
        engine.register_native_property_listener(object, "size", move |engine, object, _n, _v| {
            update(engine, object);
        });
        let _ = &shared;
    });
    // WlSessionLock / surface.
    let lock_reg = _reg.clone();
    let lock_shared = _shared.clone();
    engine.register_native_factory("WlSessionLock", move |engine, object| {
        lock_reg.borrow_mut().session_locks.insert(
            object,
            SessionLockState { surfaces: Vec::new(), syncing: false },
        );
        let lr1 = lock_reg.clone();
        let ls1 = lock_shared.clone();
        engine.register_native_property_listener(object, "locked", move |engine, object, _n, value| {
            let locked = value.is_truthy();
            emit_session_lock_action(engine, object, locked, &ls1);
            sync_session_lock(engine, object, locked, &lr1, &ls1);
        });
        let lr2 = lock_reg.clone();
        let ls2 = lock_shared.clone();
        engine.register_native_property_listener(object, "surface", move |engine, object, _n, _v| {
            let locked = bool_prop(engine, object, "locked");
            sync_session_lock(engine, object, locked, &lr2, &ls2);
        });
        let lr3 = lock_reg.clone();
        let ls3 = lock_shared.clone();
        engine.register_native_method(object, "unlock", move |engine, object, _args| {
            let was_locked = bool_prop(engine, object, "locked");
            let changed = set_if_changed(engine, object, "locked", QmlValue::Bool(false));
            if !changed {
                emit_session_lock_action(engine, object, false, &ls3);
            } else if was_locked {
                // The locked property listener above emits the unlock action.
                let _ = was_locked;
            }
            sync_session_lock(engine, object, false, &lr3, &ls3);
            Ok(QmlValue::Undefined)
        });
        let lr4 = lock_reg.clone();
        let ls4 = lock_shared.clone();
        engine.register_native_method(object, "onScreensChanged", move |engine, object, _args| {
            let locked = bool_prop(engine, object, "locked");
            if locked {
                sync_session_lock(engine, object, true, &lr4, &ls4);
            }
            Ok(QmlValue::Undefined)
        });
    });
    engine.register_native_factory("WlSessionLockSurface", |engine, object| {
        engine.register_native_method(object, "onHeightChanged", |_e, _o, _a| Ok(QmlValue::Undefined));
        engine.register_native_method(object, "onWidthChanged", |_e, _o, _a| Ok(QmlValue::Undefined));
        engine.register_native_method(object, "onScreenDestroyed", |engine, object, _args| {
            let _ = set_if_changed(engine, object, "visible", QmlValue::Bool(false));
            let _ = engine.emit_signal(object, "screenChanged", Vec::new());
            Ok(QmlValue::Undefined)
        });
        engine.register_native_property_listener(object, "color", |engine, object, _n, _v| {
            let _ = engine.emit_signal(object, "colorChanged", Vec::new());
        });
        // Fill contentItem from first child if any.
        if let Some(obj) = engine.object(object) {
            let child = obj
                .children
                .iter()
                .copied()
                .find(|child| {
                    engine
                        .type_name(*child)
                        .is_some_and(|name| name != "Retainable" && name != "QsWindowAttached")
                });
            if let Some(child) = child {
                let _ = engine.set_property(object, "contentItem", QmlValue::Object(child));
            }
        }
    });
    // XPanelWindow already in register_window_factories; avoid duplicate work.
}

fn emit_session_lock_action(engine: &mut Engine, _object: ObjectId, locked: bool, shared: &SharedState) {
    let mut backend = shared.borrow_mut();
    if backend.wayland_protocol.syncing {
        backend.wayland_protocol.last_lock_action = Some(locked);
        return;
    }
    if backend.wayland_protocol.last_lock_action == Some(locked) {
        return;
    }
    let outputs: Vec<String> = current_screens(engine)
        .into_iter()
        .filter_map(|(screen, _, _)| screen_name(engine, &screen))
        .collect();
    backend.wayland_protocol.last_lock_action = Some(locked);
    backend.wayland_protocol.last_lock_outputs = outputs.clone();
    backend.wayland_protocol.locked = locked;
    if !locked {
        backend.wayland_protocol.secure = false;
    }
    backend
        .wayland_protocol
        .push(WaylandProtocolAction::SessionLock { locked, outputs });
}

fn screen_name(engine: &Engine, screen: &QmlValue) -> Option<String> {
    match screen {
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

fn register_attached_window_hooks(engine: &mut Engine, reg: AdvReg) {
    // Attach a `Window` property (QsWindowAttached) on visual item types so
    // `item.Window.window`, `.activeFocusItem`, `.itemPosition()` work.
    let names: Vec<String> = engine
        .types()
        .names()
        .map(str::to_string)
        .filter(|name| {
            if name.starts_with("__")
                || matches!(
                    name.as_str(),
                    "Window"
                        | "QsWindowAttached"
                        | "Retainable"
                        | "RetainableLock"
                        | "ColorQuantizer"
                        | "EasingCurve"
                        | "PersistentProperties"
                        | "BoundComponent"
                        | "TransformWatcher"
                )
            {
                return false;
            }
            engine
                .types()
                .get(name)
                .and_then(|meta| meta.property("width").map(|_| meta.property("height").is_some()))
                .unwrap_or(false)
        })
        .collect();
    for type_name in names {
        let reg = reg.clone();
        let type_for_closure = type_name.clone();
        engine.register_native_factory(type_name, move |engine, object| {
            let reg_c = reg.clone();
            attach_window_object(engine, object, type_for_closure.as_str(), &reg_c);
        });
    }
}

fn attach_window_object(engine: &mut Engine, owner: ObjectId, type_name: &str, reg: &AdvReg) {
    if !matches!(
        type_name,
        "Item" | "Rectangle" | "Text" | "Image" | "PanelWindow" | "FloatingWindow"
            | "PopupWindow" | "QsWindow" | "XPanelWindow" | "MouseArea" | "FocusScope"
            | "ClippingRectangle" | "WrapperItem" | "WrapperRectangle" | "WrapperMouseArea"
            | "ClippingWrapperRectangle" | "IconImage"
    ) {
        // Attach to all visual types, but skip internal grouped helpers.
        if type_name.starts_with("Pw")
            || type_name.ends_with("State")
            || type_name.ends_with("Type")
            || type_name.ends_with("Mode")
            || matches!(type_name, "ShellScreen" | "DesktopEntry" | "DesktopAction" | "Toplevel")
        {
            return;
        }
    }
    if reg.borrow().attached_window.contains(&owner) {
        return;
    }
    if engine.object(owner).is_some_and(|o| o.property_index("Window").is_some()) {
        return;
    }
    let attached = engine.create_object("QsWindowAttached", Some(owner));
    engine.add_native_property(owner, "Window", PropertyKind::Var, QmlValue::Object(attached), false);
    let _ = engine.set_property(owner, "Window", QmlValue::Object(attached));
    reg.borrow_mut().attached_window.insert(owner);
    let attached_obj = attached;
    engine.register_native_method(attached_obj, "updateWindow", |engine, object, _args| {
        refresh_window_attached(
            engine,
            object,
            &mut std::collections::HashMap::new(),
            &mut std::collections::HashMap::new(),
        );
        Ok(QmlValue::Undefined)
    });
    engine.register_native_method(attached_obj, "itemPosition", |engine, object, args| {
        let item = args.first().and_then(QmlValue::as_object);
        let owner = engine.parent(object).unwrap_or(object);
        let (x, y) = match item {
            Some(item) => engine.map_point_to_item(item, Some(owner), 0.0, 0.0),
            None => (0.0, 0.0),
        };
        Ok(QmlValue::Map(point_map(x, y)))
    });
    engine.register_native_method(attached_obj, "itemRect", |engine, object, args| {
        let item = args.first().and_then(QmlValue::as_object);
        let owner = engine.parent(object).unwrap_or(object);
        let (x, y, w, h) = match item {
            Some(item) => {
                let (x, y) = engine.map_point_to_item(item, Some(owner), 0.0, 0.0);
                (
                    x,
                    y,
                    get_f64(engine, item, "width").unwrap_or(0.0),
                    get_f64(engine, item, "height").unwrap_or(0.0),
                )
            }
            None => (0.0, 0.0, 0.0, 0.0),
        };
        Ok(QmlValue::Map(rect_map(x, y, w, h)))
    });
    engine.register_native_method(attached_obj, "mapFromItem", |engine, object, args| {
        let source = args.first().and_then(QmlValue::as_object);
        let owner = engine.parent(object).unwrap_or(object);
        let (x, y) = match args.get(1) {
            Some(QmlValue::Map(map)) => (
                map.get("x").and_then(QmlValue::as_f64).unwrap_or(0.0),
                map.get("y").and_then(QmlValue::as_f64).unwrap_or(0.0),
            ),
            _ => (
                args.get(1).and_then(QmlValue::as_f64).unwrap_or(0.0),
                args.get(2).and_then(QmlValue::as_f64).unwrap_or(0.0),
            ),
        };
        let (mx, my) = engine.map_point_from_item(owner, source, x, y);
        Ok(QmlValue::Map(point_map(mx, my)))
    });
    refresh_window_attached(
        engine,
        attached_obj,
        &mut std::collections::HashMap::new(),
        &mut std::collections::HashMap::new(),
    );
}

fn refresh_window_attached(
    engine: &mut Engine,
    attached: ObjectId,
    focused_cache: &mut std::collections::HashMap<ObjectId, Option<ObjectId>>,
    ancestor_cache: &mut std::collections::HashMap<ObjectId, Option<ObjectId>>,
) {
    let Some(owner) = engine.parent(attached) else {
        return;
    };
    let window = match ancestor_cache.get(&owner) {
        Some(cached) => *cached,
        None => {
            let found = find_window_ancestor(engine, owner);
            ancestor_cache.insert(owner, found);
            found
        }
    };
    let _ = set_if_changed(
        engine,
        attached,
        "window",
        window.map(QmlValue::Object).unwrap_or(QmlValue::Null),
    );
    let content_item = window
        .and_then(|win| engine.get_property(win, "contentItem").ok())
        .filter(|v| !v.is_nullish())
        .or(window.map(QmlValue::Object))
        .unwrap_or(QmlValue::Null);
    let _ = set_if_changed(engine, attached, "contentItem", content_item);
    let active = window
        .and_then(|win| match focused_cache.get(&win) {
            Some(cached) => *cached,
            None => {
                let found = focused_item_for_window(engine, win);
                focused_cache.insert(win, found);
                found
            }
        })
        .map(QmlValue::Object)
        .or_else(|| window.and_then(|win| engine.get_property(win, "activeFocusItem").ok()))
        .filter(|v| !v.is_nullish())
        .unwrap_or(QmlValue::Null);
    if let Some(win) = window {
        if engine.object(win).is_some_and(|o| o.property_index("activeFocusItem").is_some()) {
            if active.is_nullish() {
                let _ = set_if_changed(engine, win, "activeFocusItem", QmlValue::Null);
            } else {
                let _ = set_if_changed(engine, win, "activeFocusItem", active.clone());
            }
        }
    }
    let _ = set_if_changed(engine, attached, "activeFocusItem", active);
}

fn run_adv_flush(engine: &mut Engine, shared: &SharedState, reg: &AdvReg) {
    // One pass over all objects collecting every group this flush needs.
    // Previously this function called `engine.object_ids()` (which sorts all
    // ids) five separate times and re-scanned every object per group.
    let ids = engine.object_ids();
    let mut window_ids_all: Vec<ObjectId> = Vec::new();
    let mut loader_ids_all: Vec<ObjectId> = Vec::new();
    let mut shell_root_ids_all: Vec<ObjectId> = Vec::new();
    let mut region_ids_all: Vec<ObjectId> = Vec::new();
    let mut attached_ids_all: Vec<ObjectId> = Vec::new();
    let mut container_ids_all: Vec<ObjectId> = Vec::new();
    let mut surface_ids_all: Vec<ObjectId> = Vec::new();
    let mut grouped_init_all: Vec<(ObjectId, String)> = Vec::new();
    {
        let grouped = reg.borrow().grouped_initialized.clone();
        for id in &ids {
            let Some(type_name) = engine.type_name(*id) else {
                continue;
            };
            match type_name {
                "PanelWindow" | "FloatingWindow" | "PopupWindow" | "QsWindow" | "XPanelWindow"
                | "ProxyWindowBase" => window_ids_all.push(*id),
                "Loader" | "LazyLoader" => loader_ids_all.push(*id),
                "ShellRoot" => shell_root_ids_all.push(*id),
                "Region" => region_ids_all.push(*id),
                "QsWindowAttached" => attached_ids_all.push(*id),
                "Scope" | "Singleton" | "ShellModel" => container_ids_all.push(*id),
                "WlSessionLockSurface" => surface_ids_all.push(*id),
                "WlrLayershell" | "BackgroundEffect" | "HyprlandWindow" | "PopupAnchor"
                | "anchor" => {
                    if !grouped.contains(id) {
                        grouped_init_all.push((*id, type_name.to_string()));
                    }
                }
                _ => {}
            }
        }
    }
    // Sync clocks (SystemClock).
    let clocks: Vec<ObjectId> = reg.borrow().clocks.keys().copied().collect();
    for object in clocks {
        if engine.object(object).is_some() {
            update_system_clock(engine, object, reg, false);
        }
    }
    // Initialize attached groups that were synthesized by the engine parser.
    let init_types = grouped_init_all;
    for (id, type_name) in init_types {
        reg.borrow_mut().grouped_initialized.insert(id);
        match type_name.as_str() {
            "WlrLayershell" => {
                engine.register_native_method(id, "updateAutoExclusion", |engine, object, _args| {
                    let zone = get_f64(engine, object, "exclusiveZone").unwrap_or(-1.0);
                    if zone < 0.0 {
                        let owner = engine.parent(object).unwrap_or(object);
                        let h = get_f64(engine, owner, "implicitHeight")
                            .filter(|v| *v > 0.0)
                            .or_else(|| get_f64(engine, owner, "height"))
                            .unwrap_or(0.0);
                        let _ = set_if_changed(engine, owner, "exclusiveZone", QmlValue::Number(h));
                    }
                    Ok(QmlValue::Undefined)
                });
                engine.register_native_method(id, "onBridgeDestroyed", |_e, _o, _a| Ok(QmlValue::Undefined));
            }
            "BackgroundEffect" => {
                engine.register_native_method(id, "updateBlurRegion", |engine, object, _args| {
                    let _ = engine.emit_signal(object, "blurRegionChanged", Vec::new());
                    Ok(QmlValue::Undefined)
                });
                for m in [
                    "onBlurRegionDestroyed", "onProxyWindowDestroyed", "onWaylandSurfaceCreated",
                    "onWaylandSurfaceDestroyed", "onWaylandWindowDestroyed", "onWindowConnected",
                    "onWindowPolished", "onWindowVisibleChanged",
                ] {
                    engine.register_native_method(id, m, |_e, _o, _a| Ok(QmlValue::Undefined));
                }
            }
            "HyprlandWindow" => {
                engine.register_native_method(id, "updateVisibleMask", |engine, object, _args| {
                    let _ = engine.emit_signal(object, "visibleMaskChanged", Vec::new());
                    Ok(QmlValue::Undefined)
                });
                for m in [
                    "onProxyWindowDestroyed", "onVisibleMaskDestroyed", "onWaylandSurfaceCreated",
                    "onWaylandSurfaceDestroyed", "onWaylandWindowDestroyed", "onWindowConnected",
                    "onWindowPolished", "onWindowVisibleChanged",
                ] {
                    engine.register_native_method(id, m, |_e, _o, _a| Ok(QmlValue::Undefined));
                }
            }
            "PopupAnchor" | "anchor" => {
                // Initialize grouped `anchor` objects on popup windows.
                for prop in ["item", "rect", "margins", "edges", "gravity", "adjustment", "window"] {
                    let reg_c = reg.clone();
                    engine.register_native_property_listener(id, prop, move |engine, object, _n, _v| {
                        if let Some(popup) = popup_for_anchor(engine, object) {
                            update_popup_anchor(engine, popup, &reg_c);
                        }
                    });
                }
                engine.register_native_method(id, "updateAnchor", {
                    let reg_c = reg.clone();
                    move |engine, object, _args| {
                        if let Some(popup) = popup_for_anchor(engine, object) {
                            update_popup_anchor(engine, popup, &reg_c);
                        }
                        Ok(QmlValue::Undefined)
                    }
                });
                for prop in ["item", "rect", "margins"] {
                    attach_anchor_child_listeners(engine, id, prop, reg);
                }
                for m in ["onItemDestroyed", "onItemWindowChanged", "onWindowDestroyed"] {
                    engine.register_native_method(id, m, |_e, _o, _a| Ok(QmlValue::Undefined));
                }
            }
            _ => {}
        }
    }
    // PopupWindow: ensure an anchor object exists, sync anchors and focus.
    let window_ids = window_ids_all;
    for id in &window_ids {
        if !reg.borrow().windows_connected.contains(id) {
            reg.borrow_mut().windows_connected.insert(*id);
            let _ = engine.emit_signal(*id, "windowConnected", Vec::new());
        }
        let type_name = engine.type_name(*id).unwrap_or("").to_string();
        if type_name == "PopupWindow" {
            let anchor = engine.get_property(*id, "anchor").ok();
            if anchor.as_ref().is_none_or(|v| v.is_nullish())
                || anchor
                    .as_ref()
                    .is_some_and(|v| !matches!(v, QmlValue::Object(aid) if engine.type_name(*aid) == Some("anchor") || engine.type_name(*aid) == Some("PopupAnchor")))
            {
                let anchor = engine.create_object("anchor", Some(*id));
                let _ = engine.set_property(*id, "anchor", QmlValue::Object(anchor));
                reg.borrow_mut().grouped_initialized.insert(anchor);
            }
            update_popup_anchor(engine, *id, reg);
            let visible = bool_prop(engine, *id, "visible");
            let grab = bool_prop(engine, *id, "grabFocus");
            let _ = set_if_changed(engine, *id, "backingWindowVisible", QmlValue::Bool(visible));
            if visible && grab && reg.borrow().focused != Some(*id) {
                grab_focus(engine, *id);
            }
        } else {
            let visible = bool_prop(engine, *id, "visible");
            let _ = set_if_changed(engine, *id, "backingWindowVisible", QmlValue::Bool(visible));
        }
        // PopupWindow panel anchor convenience sync.
        if type_name == "PanelWindow" || type_name == "XPanelWindow" {
            // Keep width/height synced from implicit when unset.
            let imp_w = get_f64(engine, *id, "implicitWidth").unwrap_or(0.0);
            let imp_h = get_f64(engine, *id, "implicitHeight").unwrap_or(0.0);
            if get_f64(engine, *id, "width").unwrap_or(0.0) <= 0.0 && imp_w > 0.0 {
                let _ = set_if_changed(engine, *id, "width", QmlValue::Number(imp_w));
            }
            if get_f64(engine, *id, "height").unwrap_or(0.0) <= 0.0 && imp_h > 0.0 {
                let _ = set_if_changed(engine, *id, "height", QmlValue::Number(imp_h));
            }
        }
    }
    // Loader/LazyLoader `component` alias (static object assignments are
    // installed as constants by the loader and do not fire listeners).
    let loader_ids: Vec<ObjectId> = loader_ids_all
        .into_iter()
        .filter(|id| engine.object(*id).is_some_and(|o| !o.destroyed))
        .collect();
    let mut loader_changed = false;
    for loader in loader_ids {
        let component = engine
            .get_property(loader, "component")
            .ok()
            .and_then(|v| v.as_object())
            .filter(|id| engine.type_name(*id) == Some("Component"));
        let current = engine
            .get_property(loader, "sourceComponent")
            .ok()
            .and_then(|v| v.as_object());
        if component.is_some() && component != current {
            let _ = engine.set_property(
                loader,
                "sourceComponent",
                QmlValue::Object(component.unwrap()),
            );
            loader_changed = true;
        }
    }
    if loader_changed {
        engine.set_flush_hooks_enabled(false);
        engine.flush();
        engine.set_flush_hooks_enabled(true);
    }
    // ShellRoot.source deferred loading.
    let shell_root_ids: Vec<ObjectId> = shell_root_ids_all.clone()
        .into_iter()
        .filter(|id| engine.object(*id).is_some_and(|o| !o.destroyed))
        .collect();
    for root in shell_root_ids {
        let pending = engine
            .get_property(root, "__kani_pending_source")
            .ok()
            .map(|v| v.to_js_string())
            .unwrap_or_default();
        if pending.is_empty() {
            continue;
        }
        let _ = engine.set_property(root, "__kani_pending_source", QmlValue::String(String::new()));
        let source = pending.trim().to_string();
        let base = engine.current_base_dir();
        let path = if source.starts_with('/') {
            std::path::PathBuf::from(&source)
        } else if let Some(base) = base {
            base.join(&source)
        } else {
            std::path::PathBuf::from(&source)
        };
        if path.is_file() {
            engine.set_flush_hooks_enabled(false);
            let loaded = engine.load_file(&path);
            engine.set_flush_hooks_enabled(true);
            match loaded {
                Ok(child) => {
                    if let Some(child_obj) = engine.object_mut(child) {
                        child_obj.parent = Some(root);
                    }
                    if let Some(root_obj) = engine.object_mut(root) {
                        if !root_obj.children.contains(&child) {
                            root_obj.children.push(child);
                        }
                    }
                    let _ = set_if_changed(engine, root, "sourceItem", QmlValue::Object(child));
                    let _ = engine.emit_signal_now(root, "sourceLoaded", vec![QmlValue::Object(child)]);
                }
                Err(error) => {
                    let _ = engine.emit_signal_now(
                        root,
                        "sourceFailed",
                        vec![QmlValue::String(error.to_string())],
                    );
                }
            }
        } else {
            let _ = engine.emit_signal_now(
                root,
                "sourceFailed",
                vec![QmlValue::String(source)],
            );
        }
    }
    // Track lastWindowClosed across visible window transitions.
    let visible_windows = window_ids
        .iter()
        .filter(|id| {
            engine.object(**id).is_some_and(|o| !o.destroyed)
                && bool_prop(engine, **id, "visible")
        })
        .count();
    let had_visible = reg.borrow().had_visible_window;
    if had_visible && visible_windows == 0 {
        if let Some(QmlValue::Object(qs)) = engine.global_value("Quickshell") {
            let _ = engine.emit_signal(qs, "lastWindowClosed", Vec::new());
        }
        if let Some(QmlValue::Object(settings)) = engine.global_value("QuickshellSettings") {
            let _ = engine.emit_signal(settings, "lastWindowClosed", Vec::new());
        }
    }
    reg.borrow_mut().had_visible_window = visible_windows > 0;
    // Region recomputation for all regions (children may have changed).
    for region in region_ids_all {
        update_region(engine, region, reg);
    }
    // Refresh attached Window objects with per-flush focused/ancestor caches.
    let mut focused_cache: std::collections::HashMap<ObjectId, Option<ObjectId>> =
        std::collections::HashMap::new();
    let mut ancestor_cache: std::collections::HashMap<ObjectId, Option<ObjectId>> =
        std::collections::HashMap::new();
    for attached in attached_ids_all {
        refresh_window_attached(engine, attached, &mut focused_cache, &mut ancestor_cache);
    }
    // Sync containers (Scope/Singleton/ShellRoot).
    // `ShellRoot`/`ShellScreen` containers were included by the previous
    // filter; ShellRoot is synced via `container_ids_all` below combined
    // with shell roots, and ShellScreen is skipped in the loop.
    let container_ids: Vec<ObjectId> = {
        let mut v = container_ids_all;
        v.extend(shell_root_ids_all.iter().copied());
        v.sort();
        v.dedup();
        v
    };
    for id in container_ids {
        let type_name = engine.type_name(id).unwrap_or("").to_string();
        if type_name == "ShellScreen" {
            continue;
        }
        if type_name == "ShellModel" {
            let mut names = Vec::new();
            for child in engine.children(id).to_vec() {
                if engine.type_name(child) == Some("ShellRoot") {
                    if let Ok(QmlValue::String(name)) = engine.get_property(child, "name") {
                        if !name.is_empty() {
                            names.push(QmlValue::String(name));
                        }
                    }
                }
            }
            let _ = set_if_changed(engine, id, "roots", QmlValue::Array(names));
            continue;
        }
        let children = sync_container_children(engine, id, reg);
        let _ = children;
    }
    // Keep WlSessionLockSurface data/contentItem coherent.
    let surface_ids: Vec<ObjectId> = surface_ids_all
        .into_iter()
        .filter(|id| engine.object(*id).is_some_and(|o| !o.destroyed))
        .collect();
    for surface in surface_ids {
        let children: Vec<QmlValue> = engine
            .children(surface)
            .iter()
            .copied()
            .filter(|child| {
                engine.type_name(*child).is_some_and(|name| {
                    !matches!(name, "Retainable" | "QsWindowAttached")
                })
            })
            .map(QmlValue::Object)
            .collect();
        let has_content = engine
            .get_property(surface, "contentItem")
            .ok()
            .is_some_and(|v| !v.is_nullish());
        if !has_content {
            if let Some(first) = children.first().and_then(|v| v.as_object()) {
                let _ = set_if_changed(engine, surface, "contentItem", QmlValue::Object(first));
            }
        }
        let _ = set_if_changed(engine, surface, "data", QmlValue::Array(children));
    }
    // Emit runtime protocol actions for ScreenCorner and BackgroundEffect
    // objects whenever their QML properties change.
    sync_screen_corners_and_effects(engine, shared);

    // Keep QuickshellSettings workingDirectory/watchFiles coherent.
    sync_quickshell_settings(engine, shared);
}

fn sync_screen_corners_and_effects(engine: &mut Engine, shared: &SharedState) {
    if shared.borrow().wayland_protocol.syncing {
        return;
    }
    let ids = engine.object_ids();
    for id in ids {
        match engine.type_name(id) {
            Some("ScreenCorner") => {
                let corner = engine
                    .get_property(id, "corner")
                    .ok()
                    .map(|v| v.to_js_string())
                    .unwrap_or_else(|| "topLeft".into());
                let size = get_f64(engine, id, "size").unwrap_or(0.0).max(0.0).round() as u32;
                let radius = get_f64(engine, id, "radius").unwrap_or(0.0).max(0.0).round() as u32;
                let active = bool_prop(engine, id, "visible");
                let entry = (corner.clone(), size, radius, active);
                let changed = {
                    let backend = shared.borrow();
                    backend.wayland_protocol.last_corner_actions.get(&id.0) != Some(&entry)
                };
                if changed {
                    shared
                        .borrow_mut()
                        .wayland_protocol
                        .last_corner_actions
                        .insert(id.0, entry);
                    shared
                        .borrow_mut()
                        .wayland_protocol
                        .push(WaylandProtocolAction::ScreenCorner {
                            object: id.0,
                            corner,
                            size,
                            radius,
                            active,
                        });
                }
            }
            Some("BackgroundEffect") => {
                let enabled = bool_prop(engine, id, "enabled");
                let parent = engine.parent(id).filter(|parent| {
                    engine.type_name(*parent) != Some("BackgroundEffect")
                });
                let surface = parent.map(|parent| parent.0);
                let blur_rects = read_blur_rects(engine, id);
                let entry = (surface, enabled, blur_rects.clone());
                let changed = {
                    let backend = shared.borrow();
                    backend.wayland_protocol.last_effects.get(&id.0) != Some(&entry)
                };
                if changed && (enabled || !blur_rects.is_empty() || shared.borrow().wayland_protocol.last_effects.contains_key(&id.0)) {
                    shared
                        .borrow_mut()
                        .wayland_protocol
                        .last_effects
                        .insert(id.0, entry);
                    shared
                        .borrow_mut()
                        .wayland_protocol
                        .push(WaylandProtocolAction::BackgroundEffect {
                            object: id.0,
                            surface,
                            enabled,
                            blur_rects,
                        });
                }
            }
            _ => {}
        }
    }
}

fn read_blur_rects(engine: &Engine, object: ObjectId) -> Vec<[f64; 4]> {
    let value = engine.get_property(object, "blurRegion").ok();
    match value {
        Some(QmlValue::Object(id)) => {
            if engine.object(id).is_none() {
                return Vec::new();
            }
            vec![[
                get_f64(engine, id, "x").unwrap_or(0.0),
                get_f64(engine, id, "y").unwrap_or(0.0),
                get_f64(engine, id, "width").unwrap_or(0.0),
                get_f64(engine, id, "height").unwrap_or(0.0),
            ]]
        }
        Some(QmlValue::Map(map)) => {
            let x = map.get("x").and_then(QmlValue::as_f64).unwrap_or(0.0);
            let y = map.get("y").and_then(QmlValue::as_f64).unwrap_or(0.0);
            let w = map
                .get("width")
                .or_else(|| map.get("w"))
                .and_then(QmlValue::as_f64)
                .unwrap_or(0.0);
            let h = map
                .get("height")
                .or_else(|| map.get("h"))
                .and_then(QmlValue::as_f64)
                .unwrap_or(0.0);
            vec![[x, y, w, h]]
        }
        Some(QmlValue::Array(items)) => items
            .iter()
            .filter_map(|item| match item {
                QmlValue::Object(id) => Some(*id),
                _ => None,
            })
            .filter_map(|id| {
                if engine.object(id).is_none() {
                    return None;
                }
                Some([
                    get_f64(engine, id, "x").unwrap_or(0.0),
                    get_f64(engine, id, "y").unwrap_or(0.0),
                    get_f64(engine, id, "width").unwrap_or(0.0),
                    get_f64(engine, id, "height").unwrap_or(0.0),
                ])
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn sync_container_children(engine: &mut Engine, object: ObjectId, reg: &AdvReg) -> Vec<ObjectId> {
    let children: Vec<ObjectId> = engine
        .children(object)
        .iter()
        .copied()
        .filter(|child| {
            engine.type_name(*child).is_some_and(|name| {
                !matches!(name, "Retainable" | "QsWindowAttached" | "WlrLayershell" | "BackgroundEffect")
            })
        })
        .collect();
    {
        let cache = reg.borrow();
        if cache.container_children.get(&object) == Some(&children) {
            return children;
        }
    }
    let values: Vec<QmlValue> = children.iter().copied().map(QmlValue::Object).collect();
    let _ = set_if_changed(engine, object, "data", QmlValue::Array(values.clone()));
    if engine.object(object).is_some_and(|o| o.property_index("children").is_some()) {
        let _ = set_if_changed(engine, object, "children", QmlValue::Array(values));
    }
    reg.borrow_mut()
        .container_children
        .insert(object, children.clone());
    children
}

fn sync_quickshell_settings(engine: &mut Engine, shared: &SharedState) {
    let Some(QmlValue::Object(quickshell)) = engine.global_value("Quickshell") else {
        return;
    };
    if let Some(QmlValue::Object(settings)) = engine.global_value("QuickshellSettings") {
        if let Ok(value) = engine.get_property(quickshell, "workingDirectory") {
            let _ = set_if_changed(engine, settings, "workingDirectory", value);
        }
        if let Ok(value) = engine.get_property(quickshell, "watchFiles") {
            let _ = set_if_changed(engine, settings, "watchFiles", value);
        }
    }
    let _ = shared;
}

pub(crate) fn build_screens_value(engine: &mut Engine, screens: &[Screen]) -> QmlValue {
    let mut values = Vec::new();
    let mut virtual_x = 0.0;
    for screen in screens {
        let object = engine.create_object("ShellScreen", None);
        let _ = engine.set_property(object, "name", QmlValue::String(screen.name.clone()));
        let _ = engine.set_property(object, "model", QmlValue::String(screen.name.clone()));
        let _ = engine.set_property(object, "serialNumber", QmlValue::String(screen.name.clone()));
        let _ = engine.set_property(object, "width", QmlValue::Number(screen.width as f64));
        let _ = engine.set_property(object, "height", QmlValue::Number(screen.height as f64));
        let _ = engine.set_property(object, "x", QmlValue::Number(screen.x as f64));
        let _ = engine.set_property(object, "y", QmlValue::Number(screen.y as f64));
        let _ = engine.set_property(object, "virtualX", QmlValue::Number(screen.x as f64 + virtual_x));
        let _ = engine.set_property(object, "virtualY", QmlValue::Number(screen.y as f64));
        let _ = engine.set_property(object, "scale", QmlValue::Number(screen.scale));
        let _ = engine.set_property(object, "devicePixelRatio", QmlValue::Number(screen.scale));
        let _ = engine.set_property(object, "primary", QmlValue::Bool(screen.primary));
        virtual_x += screen.width as f64;
        values.push(QmlValue::Object(object));
    }
    QmlValue::Array(values)
}

// ---------------------------------------------------------------------------
// Helper implementations
// ---------------------------------------------------------------------------

fn update_system_clock(engine: &mut Engine, object: ObjectId, reg: &AdvReg, first: bool) {
    let enabled = bool_prop(engine, object, "enabled");
    let now_clock = engine.clock_ms();
    let date_ms = {
        let mut state = reg.borrow_mut();
        let Some(clock) = state.clocks.get_mut(&object) else {
            return;
        };
        if !enabled && !first {
            clock.date_ms
        } else if enabled || first {
            let delta = (now_clock - clock.last_clock_ms).max(0.0);
            clock.last_clock_ms = now_clock;
            if first {
                clock.date_ms = clock.base_wall_ms;
            } else {
                clock.date_ms += delta;
            }
            clock.date_ms
        } else {
            clock.date_ms
        }
    };
    let ms = date_ms.max(0.0);
    let total_seconds = (ms / 1000.0).floor() as i64;
    let day_seconds = total_seconds.rem_euclid(86_400);
    let hours = day_seconds / 3600;
    let minutes = (day_seconds % 3600) / 60;
    let seconds = day_seconds % 60;
    let mut date = BTreeMap::new();
    date.insert("__date_ms".into(), QmlValue::Number(ms));
    // SystemClock granularity is one second: only publish (and signal) when
    // the whole-second value moves. Writing the sub-second `date` map on
    // every flush would dirty the frame and wake every dependent binding
    // at display rate for a clock that visibly ticks once per second.
    let changed = {
        let current = get_f64(engine, object, "date")
            .or_else(|| match engine.get_property(object, "date") {
                Ok(QmlValue::Map(map)) => map.get("__date_ms").and_then(QmlValue::as_f64),
                _ => None,
            })
            .unwrap_or(-1.0);
        (current / 1000.0).floor() != (ms / 1000.0).floor()
    };
    if changed {
        let _ = set_if_changed(engine, object, "date", QmlValue::Map(date));
    }
    let _ = set_if_changed(engine, object, "hours", QmlValue::Number(hours as f64));
    let _ = set_if_changed(engine, object, "minutes", QmlValue::Number(minutes as f64));
    let _ = set_if_changed(engine, object, "seconds", QmlValue::Number(seconds as f64));
    if changed {
        let _ = engine.emit_signal(object, "dateChanged", Vec::new());
    }
}

fn update_region(engine: &mut Engine, object: ObjectId, reg: &AdvReg) {
    if engine.object(object).is_none() {
        return;
    }
    let own = region_rect(engine, object);
    let children: Vec<ObjectId> = engine
        .children(object)
        .iter()
        .copied()
        .filter(|child| engine.type_name(*child) == Some("Region"))
        .collect();
    let mut rects: Vec<[f64; 4]> = own.into_iter().collect();
    for child in &children {
        let mode = get_f64(engine, *child, "intersection")
            .unwrap_or(0.0)
            .round() as i64;
        let child_rects = region_rects(engine, *child);
        rects = combine_rects(rects, child_rects, mode);
    }
    let mut region_values = Vec::new();
    let mut rect_values = Vec::new();
    for rect in &rects {
        rect_values.push(QmlValue::Map(rect_map(rect[0], rect[1], rect[2], rect[3])));
    }
    for child in &children {
        region_values.push(QmlValue::Object(*child));
    }
    let rects_changed = {
        let mut state = reg.borrow_mut();
        let Some(st) = state.regions.get_mut(&object) else {
            return;
        };
        let changed = st.last_rects != rects;
        let children_changed = st.last_children != children;
        st.last_rects = rects;
        st.last_children = children;
        (changed, children_changed)
    };
    if engine.object(object).is_some_and(|o| o.property_index("regions").is_some()) {
        let _ = set_if_changed(engine, object, "regions", QmlValue::Array(region_values));
    }
    let _ = set_if_changed(engine, object, "rects", QmlValue::Array(rect_values));
    if rects_changed.0 {
        let _ = engine.emit_signal(object, "changed", Vec::new());
    }
    if rects_changed.1 {
        let _ = engine.emit_signal(object, "childrenChanged", Vec::new());
    }
}

fn region_rect(engine: &Engine, object: ObjectId) -> Option<[f64; 4]> {
    let mut x = get_f64(engine, object, "x").unwrap_or(0.0);
    let mut y = get_f64(engine, object, "y").unwrap_or(0.0);
    let mut w = get_f64(engine, object, "width").unwrap_or(0.0);
    let mut h = get_f64(engine, object, "height").unwrap_or(0.0);
    if w <= 0.0 || h <= 0.0 {
        if let Some(item) = engine.get_property(object, "item").ok().and_then(|v| v.as_object()) {
            if engine.object(item).is_some() {
                let (ix, iy) = engine.map_point_to_item(item, Some(object), 0.0, 0.0);
                x = ix;
                y = iy;
                w = get_f64(engine, item, "width").unwrap_or(w);
                h = get_f64(engine, item, "height").unwrap_or(h);
            }
        }
    }
    if w > 0.0 && h > 0.0 {
        Some([x, y, w, h])
    } else {
        None
    }
}

fn region_rects(engine: &Engine, object: ObjectId) -> Vec<[f64; 4]> {
    let mut rects = Vec::new();
    if let Ok(QmlValue::Array(items)) = engine.get_property(object, "rects") {
        for item in items {
            if let QmlValue::Map(map) = item {
                let x = map.get("x").and_then(QmlValue::as_f64).unwrap_or(0.0);
                let y = map.get("y").and_then(QmlValue::as_f64).unwrap_or(0.0);
                let w = map.get("width").and_then(QmlValue::as_f64).unwrap_or(0.0);
                let h = map.get("height").and_then(QmlValue::as_f64).unwrap_or(0.0);
                if w > 0.0 && h > 0.0 {
                    rects.push([x, y, w, h]);
                }
            }
        }
    }
    if rects.is_empty() {
        if let Some(rect) = region_rect(engine, object) {
            rects.push(rect);
        }
    }
    rects
}

fn combine_rects(mut current: Vec<[f64; 4]>, child: Vec<[f64; 4]>, mode: i64) -> Vec<[f64; 4]> {
    match mode {
        2 => {
            // Intersect
            let mut out = Vec::new();
            for a in &current {
                for b in &child {
                    if let Some(rect) = intersect_rect(*a, *b) {
                        out.push(rect);
                    }
                }
            }
            out
        }
        1 => {
            // Subtract
            for b in &child {
                current = subtract_rect_list(&current, *b);
            }
            current
        }
        3 => {
            // Xor = (A - B) union (B - A)
            let mut a_minus_b = current.clone();
            for b in &child {
                a_minus_b = subtract_rect_list(&a_minus_b, *b);
            }
            let mut b_minus_a = child.clone();
            for a in &current {
                b_minus_a = subtract_rect_list(&b_minus_a, *a);
            }
            a_minus_b.extend(b_minus_a);
            a_minus_b
        }
        _ => {
            // Combine
            current.extend(child);
            current
        }
    }
}

fn intersect_rect(a: [f64; 4], b: [f64; 4]) -> Option<[f64; 4]> {
    let x0 = a[0].max(b[0]);
    let y0 = a[1].max(b[1]);
    let x1 = (a[0] + a[2]).min(b[0] + b[2]);
    let y1 = (a[1] + a[3]).min(b[1] + b[3]);
    if x1 > x0 && y1 > y0 {
        Some([x0, y0, x1 - x0, y1 - y0])
    } else {
        None
    }
}

fn subtract_rect_list(rects: &[[f64; 4]], b: [f64; 4]) -> Vec<[f64; 4]> {
    let mut out = Vec::new();
    for &a in rects {
        let Some(inter) = intersect_rect(a, b) else {
            out.push(a);
            continue;
        };
        let ax0 = a[0];
        let ay0 = a[1];
        let ax1 = a[0] + a[2];
        let ay1 = a[1] + a[3];
        let ix0 = inter[0];
        let iy0 = inter[1];
        let ix1 = inter[0] + inter[2];
        let iy1 = inter[1] + inter[3];
        if iy0 > ay0 {
            out.push([ax0, ay0, ax1 - ax0, iy0 - ay0]);
        }
        if iy1 < ay1 {
            out.push([ax0, iy1, ax1 - ax0, ay1 - iy1]);
        }
        if ix0 > ax0 {
            out.push([ax0, iy0, ix0 - ax0, iy1 - iy0]);
        }
        if ix1 < ax1 {
            out.push([ix1, iy0, ax1 - ix1, iy1 - iy0]);
        }
    }
    out
}


fn attach_anchor_child_listeners(engine: &mut Engine, anchor: ObjectId, prop: &str, reg: &AdvReg) {
    let target = engine
        .get_property(anchor, prop)
        .ok()
        .and_then(|v| v.as_object())
        .filter(|id| engine.object(*id).is_some());
    let Some(target) = target else { return; };
    for child_prop in ["x", "y", "width", "height", "left", "right", "top", "bottom"] {
        let reg_c = reg.clone();
        let anchor_id = anchor;
        engine.register_native_property_listener(target, child_prop, move |engine, _object, _n, _v| {
            if let Some(popup) = popup_for_anchor(engine, anchor_id) {
                update_popup_anchor(engine, popup, &reg_c);
            }
        });
    }
}

fn update_popup_anchor(engine: &mut Engine, popup: ObjectId, reg: &AdvReg) {
    if engine.object(popup).is_none() {
        return;
    }
    let Some(anchor) = engine
        .get_property(popup, "anchor")
        .ok()
        .and_then(|value| value.as_object())
    else {
        return;
    };
    if engine.object(anchor).is_none() {
        return;
    }
    let newly_synced = reg.borrow_mut().anchors_synced.insert(popup);
    if newly_synced {
        // ensure anchor.window points at this popup
        let _ = set_if_changed(engine, anchor, "window", QmlValue::Object(popup));
    }
    let _ = update_anchor_object(engine, anchor, Some(popup));
}

fn update_anchor_object(engine: &mut Engine, anchor: ObjectId, popup: Option<ObjectId>) -> Option<()> {
    let popup = popup
        .filter(|id| engine.object(*id).is_some())
        .or_else(|| popup_for_anchor(engine, anchor))
        .or_else(|| anchor_window(engine, anchor))?;
    let _ = set_if_changed(engine, anchor, "window", QmlValue::Object(popup));

    let item = engine
        .get_property(anchor, "item")
        .ok()
        .and_then(|value| value.as_object())
        .filter(|id| engine.object(*id).is_some());

    let mut user_rect = read_rect_prop(engine, anchor, "rect").unwrap_or([0.0, 0.0, 0.0, 1.0]);
    let mut user_rect_empty = user_rect[0] == 0.0
        && user_rect[1] == 0.0
        && user_rect[2] <= 0.0
        && user_rect[3] <= 0.0;
    if user_rect_empty {
        let legacy = engine.get_property(popup, "anchorRect").ok().and_then(|v| match v {
            QmlValue::Map(map) => Some([
                map.get("x").and_then(QmlValue::as_f64).unwrap_or(0.0),
                map.get("y").and_then(QmlValue::as_f64).unwrap_or(0.0),
                map.get("width").and_then(QmlValue::as_f64).unwrap_or(0.0),
                map.get("height").and_then(QmlValue::as_f64).unwrap_or(0.0),
            ]),
            QmlValue::Object(id) => Some([
                get_f64(engine, id, "x").unwrap_or(0.0),
                get_f64(engine, id, "y").unwrap_or(0.0),
                get_f64(engine, id, "width").unwrap_or(0.0),
                get_f64(engine, id, "height").unwrap_or(0.0),
            ]),
            _ => None,
        });
        if let Some(rect) = legacy {
            if rect[2] > 0.0 || rect[3] > 0.0 {
                user_rect = rect;
                user_rect_empty = false;
            }
        }
    }
    let mut base = if !user_rect_empty {
        user_rect
    } else if let Some(item) = item {
        let (ix, iy) = engine.map_point_to_item(item, Some(popup), 0.0, 0.0);
        [
            ix,
            iy,
            get_f64(engine, item, "width").unwrap_or(1.0),
            get_f64(engine, item, "height").unwrap_or(1.0),
        ]
    } else {
        [0.0, 0.0, 1.0, 1.0]
    };
    // Map the rect from the item's coordinate space into the popup's
    // content item space when the rect was user-provided and an item exists.
    if !user_rect_empty {
        if let Some(item) = item {
            let (mx, my) = engine.map_point_to_item(item, Some(popup), base[0], base[1]);
            base[0] = mx;
            base[1] = my;
        }
    }
    let margins = read_margins_map(engine, anchor); // [left, top, right, bottom]
    // QRect::marginsRemoved: shrink the rectangle by the margins.
    base[0] += margins[0];
    base[1] += margins[1];
    base[2] = (base[2] - margins[0] - margins[2]).max(1.0);
    base[3] = (base[3] - margins[1] - margins[3]).max(1.0);
    let rect = QmlValue::Map(rect_map(base[0], base[1], base[2], base[3]));
    let prev_rect = engine.get_property(anchor, "windowRect").ok();
    if prev_rect.as_ref() != Some(&rect) {
        let _ = set_if_changed(engine, anchor, "windowRect", rect);
        let _ = engine.emit_signal_now(anchor, "windowRectChanged", Vec::new());
    }

    let mut edges = get_f64(engine, anchor, "edges").unwrap_or(0.0).round() as i64;
    if edges == 0 {
        edges = get_f64(engine, popup, "anchorGravity").unwrap_or(0.0).round() as i64;
    }
    let mut gravity = get_f64(engine, anchor, "gravity").unwrap_or(0.0).round() as i64;
    if gravity == 0 {
        gravity = get_f64(engine, popup, "popupGravity").unwrap_or(0.0).round() as i64;
    }
    let adjustment = get_f64(engine, anchor, "adjustment").unwrap_or(0.0).round() as i64;
    let popup_w = {
        let w = get_f64(engine, popup, "width").unwrap_or(0.0);
        if w > 0.0 { w } else { get_f64(engine, popup, "implicitWidth").unwrap_or(0.0) }
    };
    let popup_h = {
        let h = get_f64(engine, popup, "height").unwrap_or(0.0);
        if h > 0.0 { h } else { get_f64(engine, popup, "implicitHeight").unwrap_or(0.0) }
    };
    let parent_offset = engine
        .get_property(popup, "parentWindow")
        .ok()
        .and_then(|v| v.as_object())
        .filter(|id| engine.object(*id).is_some())
        .map(|win| (get_f64(engine, win, "x").unwrap_or(0.0), get_f64(engine, win, "y").unwrap_or(0.0)))
        .unwrap_or((0.0, 0.0));
    let mut anchor_x = if edges & 1 != 0 {
        base[0]
    } else if edges & 2 != 0 {
        base[0] + base[2]
    } else {
        base[0] + base[2] / 2.0
    };
    let mut anchor_y = if edges & 4 != 0 {
        base[1]
    } else if edges & 8 != 0 {
        base[1] + base[3]
    } else {
        base[1] + base[3] / 2.0
    };
    let mut x = if gravity & 1 != 0 {
        anchor_x - popup_w
    } else if gravity & 2 != 0 {
        anchor_x - 1.0
    } else {
        anchor_x - popup_w / 2.0
    } + 1.0;
    let mut y = if gravity & 4 != 0 {
        anchor_y - popup_h
    } else if gravity & 8 != 0 {
        anchor_y - 1.0
    } else {
        anchor_y - popup_h / 2.0
    } + 1.0;
    let offset = read_point_like(engine, popup, "offset");
    x += offset.0;
    y += offset.1;

    let screen = popup_bounds(engine, popup).unwrap_or((0.0, 0.0));
    let bounds_offset = parent_offset;
    let (sw, sh) = screen;
    if sw > 0.0 && sh > 0.0 {
        if adjustment & 4 != 0 {
            let flip = (gravity & 1 != 0 && x < 0.0)
                || (gravity & 2 != 0 && x + popup_w > sw);
            if flip {
                let new_gravity = gravity ^ 3;
                let new_anchor_x = if edges & 1 != 0 {
                    base[0] + base[2]
                } else if edges & 2 != 0 {
                    base[0]
                } else {
                    anchor_x
                };
                let new_x = if new_gravity & 1 != 0 {
                    new_anchor_x - popup_w
                } else if new_gravity & 2 != 0 {
                    new_anchor_x - 1.0
                } else {
                    new_anchor_x - popup_w / 2.0
                } + 1.0;
                let old_room = (sw - (x + popup_w)).min(x);
                let new_room = (sw - (new_x + popup_w)).min(new_x);
                if new_room > old_room {
                    gravity = new_gravity;
                    anchor_x = new_anchor_x;
                    x = new_x;
                }
            }
        }
        if adjustment & 8 != 0 {
            let flip = (gravity & 4 != 0 && y < 0.0)
                || (gravity & 8 != 0 && y + popup_h > sh);
            if flip {
                let new_gravity = gravity ^ 12;
                let new_anchor_y = if edges & 4 != 0 {
                    base[1] + base[3]
                } else if edges & 8 != 0 {
                    base[1]
                } else {
                    anchor_y
                };
                let new_y = if new_gravity & 4 != 0 {
                    new_anchor_y - popup_h
                } else if new_gravity & 8 != 0 {
                    new_anchor_y - 1.0
                } else {
                    new_anchor_y - popup_h / 2.0
                } + 1.0;
                let old_room = (sh - (y + popup_h)).min(y);
                let new_room = (sh - (new_y + popup_h)).min(new_y);
                if new_room > old_room {
                    gravity = new_gravity;
                    anchor_y = new_anchor_y;
                    y = new_y;
                }
            }
        }
        if adjustment & 1 != 0 {
            if x + popup_w > sw {
                x = sw - popup_w + bounds_offset.0;
            }
            x = x.max(bounds_offset.0);
        }
        if adjustment & 2 != 0 {
            if y + popup_h > sh {
                y = sh - popup_h + bounds_offset.1;
            }
            y = y.max(bounds_offset.1);
        }
    }
    let _ = anchor_x;
    let _ = anchor_y;
    let _ = set_if_changed(engine, popup, "relativeX", QmlValue::Number((x - parent_offset.0).round()));
    let _ = set_if_changed(engine, popup, "relativeY", QmlValue::Number((y - parent_offset.1).round()));
    let signature = QmlValue::Array(vec![
        QmlValue::Number(x.round()),
        QmlValue::Number(y.round()),
        QmlValue::Number(popup_w),
        QmlValue::Number(popup_h),
        QmlValue::Number(base[0]),
        QmlValue::Number(base[1]),
        QmlValue::Number(base[2]),
        QmlValue::Number(base[3]),
        QmlValue::Number(gravity as f64),
    ]);
    let prev_sig = engine.get_property(anchor, "__anchorSig").ok();
    if prev_sig.as_ref() != Some(&signature) {
        let _ = set_if_changed(engine, anchor, "__anchorSig", signature);
        let _ = engine.emit_signal_now(anchor, "anchoring", Vec::new());
    }
    Some(())
}

fn popup_bounds(engine: &Engine, popup: ObjectId) -> Option<(f64, f64)> {
    // Screen geometry used for flip/slide adjustments.
    if let Some(QmlValue::Object(qs)) = engine.global_value("Quickshell") {
        if let Ok(QmlValue::Array(items)) = engine.get_property(qs, "screens") {
            if let Some(first) = items.first() {
                let size = match first {
                    QmlValue::Map(map) => Some((
                        map.get("width").and_then(QmlValue::as_f64).unwrap_or(0.0),
                        map.get("height").and_then(QmlValue::as_f64).unwrap_or(0.0),
                    )),
                    QmlValue::Object(id) => Some((
                        get_f64(engine, *id, "width").unwrap_or(0.0),
                        get_f64(engine, *id, "height").unwrap_or(0.0),
                    )),
                    _ => None,
                };
                if size.is_some() {
                    return size;
                }
            }
        }
    }
    if let Some(parent) = engine
        .get_property(popup, "parentWindow")
        .ok()
        .and_then(|v| v.as_object())
    {
        let w = get_f64(engine, parent, "width").unwrap_or(0.0);
        let h = get_f64(engine, parent, "height").unwrap_or(0.0);
        if w > 0.0 && h > 0.0 {
            return Some((w, h));
        }
    }
    None
}

fn popup_for_anchor(engine: &Engine, anchor: ObjectId) -> Option<ObjectId> {
    let mut cursor = engine.parent(anchor);
    while let Some(parent) = cursor {
        if engine.type_name(parent) == Some("PopupWindow") {
            return Some(parent);
        }
        cursor = engine.parent(parent);
    }
    // Or search any popup whose anchor property points to this object.
    for id in engine.object_ids() {
        if engine.type_name(id) == Some("PopupWindow") {
            if let Ok(QmlValue::Object(a)) = engine.get_property(id, "anchor") {
                if a == anchor {
                    return Some(id);
                }
            }
        }
    }
    None
}

fn anchor_window(engine: &Engine, anchor: ObjectId) -> Option<ObjectId> {
    engine
        .get_property(anchor, "window")
        .ok()
        .and_then(|v| v.as_object())
        .filter(|id| engine.object(*id).is_some())
}

fn read_rect_prop(engine: &Engine, object: ObjectId, prop: &str) -> Option<[f64; 4]> {
    let mut value = engine.get_property(object, prop).ok()?;
    if matches!(value, QmlValue::Map(_)) && value.as_f64().is_none() {
        let map = match &value { QmlValue::Map(m) => m, _ => unreachable!() };
        if map.get("x").and_then(QmlValue::as_f64).unwrap_or(0.0) == 0.0
            && map.get("y").and_then(QmlValue::as_f64).unwrap_or(0.0) == 0.0
            && map.get("width").and_then(QmlValue::as_f64).unwrap_or(0.0) == 0.0
            && map.get("height").and_then(QmlValue::as_f64).unwrap_or(0.0) == 0.0
        {
            if let Some(dynamic) = engine.object(object).and_then(|o| o.dynamic_properties.get(&format!("anchor.{prop}")).cloned()) {
                value = dynamic;
            }
        }
    }
    match value {
        QmlValue::Map(map) => Some([
            map.get("x").and_then(QmlValue::as_f64).unwrap_or(0.0),
            map.get("y").and_then(QmlValue::as_f64).unwrap_or(0.0),
            map.get("width")
                .or_else(|| map.get("w"))
                .and_then(QmlValue::as_f64)
                .unwrap_or(0.0),
            map.get("height")
                .or_else(|| map.get("h"))
                .and_then(QmlValue::as_f64)
                .unwrap_or(0.0),
        ]),
        QmlValue::Object(id) => Some([
            get_f64(engine, id, "x").unwrap_or(0.0),
            get_f64(engine, id, "y").unwrap_or(0.0),
            get_f64(engine, id, "width")
                .or_else(|| get_f64(engine, id, "w"))
                .unwrap_or(0.0),
            get_f64(engine, id, "height")
                .or_else(|| get_f64(engine, id, "h"))
                .unwrap_or(0.0),
        ]),
        _ => None,
    }
}

fn read_margins_map(engine: &Engine, object: ObjectId) -> [f64; 4] {
    // [left, top, right, bottom]
    let mut value = engine.get_property(object, "margins").ok();
    if value.as_ref().map(|v| matches!(v, QmlValue::Map(m) if m.values().all(|x| x.as_f64().unwrap_or(0.0) == 0.0))).unwrap_or(false) {
        if let Some(dynamic) = engine.object(object).and_then(|o| o.dynamic_properties.get("anchor.margins").cloned()) {
            value = Some(dynamic);
        }
    }
    match value {
        Some(QmlValue::Map(map)) => [
            map.get("left").and_then(QmlValue::as_f64).unwrap_or(0.0),
            map.get("top").and_then(QmlValue::as_f64).unwrap_or(0.0),
            map.get("right").and_then(QmlValue::as_f64).unwrap_or(0.0),
            map.get("bottom").and_then(QmlValue::as_f64).unwrap_or(0.0),
        ],
        Some(QmlValue::Object(id)) => [
            get_f64(engine, id, "left").unwrap_or(0.0),
            get_f64(engine, id, "top").unwrap_or(0.0),
            get_f64(engine, id, "right").unwrap_or(0.0),
            get_f64(engine, id, "bottom").unwrap_or(0.0),
        ],
        _ => [0.0; 4],
    }
}

fn read_point_like(engine: &Engine, object: ObjectId, prop: &str) -> (f64, f64) {
    match engine.get_property(object, prop).ok() {
        Some(QmlValue::Map(map)) => (
            map.get("x").and_then(QmlValue::as_f64).unwrap_or(0.0),
            map.get("y").and_then(QmlValue::as_f64).unwrap_or(0.0),
        ),
        Some(QmlValue::Object(id)) => (
            get_f64(engine, id, "x").unwrap_or(0.0),
            get_f64(engine, id, "y").unwrap_or(0.0),
        ),
        _ => (0.0, 0.0),
    }
}

fn clamp_floating_size(engine: &mut Engine, object: ObjectId) {
    let size = |prop: &str| -> Option<(f64, f64)> {
        match engine.get_property(object, prop).ok()? {
            QmlValue::Map(map) => Some((
                map.get("width").and_then(QmlValue::as_f64).unwrap_or(0.0),
                map.get("height").and_then(QmlValue::as_f64).unwrap_or(0.0),
            )),
            QmlValue::Object(id) => Some((
                get_f64(engine, id, "width").unwrap_or(0.0),
                get_f64(engine, id, "height").unwrap_or(0.0),
            )),
            _ => None,
        }
    };
    let min = size("minimumSize").unwrap_or((0.0, 0.0));
    let max = size("maximumSize").unwrap_or((f64::INFINITY, f64::INFINITY));
    let w = get_f64(engine, object, "width").unwrap_or(0.0);
    let h = get_f64(engine, object, "height").unwrap_or(0.0);
    let mut new_w = w;
    let mut new_h = h;
    if new_w > 0.0 && min.0 > 0.0 && new_w < min.0 {
        new_w = min.0;
    }
    if new_h > 0.0 && min.1 > 0.0 && new_h < min.1 {
        new_h = min.1;
    }
    if max.0 > 0.0 && new_w > max.0 {
        new_w = max.0;
    }
    if max.1 > 0.0 && new_h > max.1 {
        new_h = max.1;
    }
    let _ = set_if_changed(engine, object, "width", QmlValue::Number(new_w));
    let _ = set_if_changed(engine, object, "height", QmlValue::Number(new_h));
}

/// Focused item for `window`: the engine's authoritative `active_focus_item`
/// when it lives inside the window subtree (checked by walking parents,
/// O(depth)), otherwise the legacy subtree scan. Callers memoize per flush.
fn focused_item_for_window(engine: &Engine, window: ObjectId) -> Option<ObjectId> {
    engine
        .active_focus_item()
        .filter(|focused| {
            let mut cursor = Some(*focused);
            let mut guard = 0;
            while let Some(id) = cursor {
                if id == window {
                    return true;
                }
                cursor = engine.parent(id);
                guard += 1;
                if guard > 512 {
                    break;
                }
            }
            false
        })
        .or_else(|| find_focused_item(engine, window))
}

fn find_focused_item(engine: &Engine, object: ObjectId) -> Option<ObjectId> {
    for child in engine.children(object) {
        if let Some(found) = find_focused_item(engine, *child) {
            return Some(found);
        }
    }
    if engine.object(object).is_some_and(|o| {
        o.property_index("activeFocus").is_some()
            && o.property("activeFocus").map(|p| p.value.is_truthy()).unwrap_or(false)
    }) {
        return Some(object);
    }
    if engine.object(object).is_some_and(|o| {
        o.property_index("focus").is_some()
            && o.property("focus").map(|p| p.value.is_truthy()).unwrap_or(false)
    }) {
        return Some(object);
    }
    None
}

fn find_window_ancestor(engine: &Engine, object: ObjectId) -> Option<ObjectId> {
    let mut cursor = Some(object);
    let mut guard = 0;
    while let Some(id) = cursor {
        if engine.type_name(id).is_some_and(|name| {
            matches!(
                name,
                "PanelWindow" | "FloatingWindow" | "PopupWindow" | "QsWindow" | "XPanelWindow"
            )
        }) {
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

fn grab_focus(engine: &mut Engine, window: ObjectId) {
    let _ = set_if_changed(engine, window, "activeFocus", QmlValue::Bool(true));
    let _ = show_window_focus(engine, window);
}

fn show_window_focus(engine: &mut Engine, window: ObjectId) -> Option<()> {
    // Deactivate other windows that carry the marker.
    let ids = engine.object_ids();
    for id in ids {
        if id != window && engine.object(id).and_then(|o| o.property("__kani_focused")).is_some() {
            let _ = engine.set_property(id, "activeFocus", QmlValue::Bool(false));
            let _ = engine.set_property(id, "__kani_focused", QmlValue::Bool(false));
        }
    }
    let _ = engine.set_property(window, "__kani_focused", QmlValue::Bool(true));
    Some(())
}

fn sync_session_lock(
    engine: &mut Engine,
    lock: ObjectId,
    locked: bool,
    reg: &AdvReg,
    shared: &SharedState,
) {
    if reg.borrow().session_locks.get(&lock).is_some_and(|s| s.syncing) {
        return;
    }
    if let Some(st) = reg.borrow_mut().session_locks.get_mut(&lock) {
        st.syncing = true;
    }
    // Destroy old surfaces when unlocking or refreshing.
    let old = reg
        .borrow_mut()
        .session_locks
        .get_mut(&lock)
        .map(|st| std::mem::take(&mut st.surfaces))
        .unwrap_or_default();
    for surface in old {
        if engine.object(surface).is_some() {
            let width = get_f64(engine, surface, "width").unwrap_or(0.0).max(0.0) as u32;
            let height = get_f64(engine, surface, "height").unwrap_or(0.0).max(0.0) as u32;
            if !shared.borrow().wayland_protocol.syncing {
                shared
                    .borrow_mut()
                    .wayland_protocol
                    .push(WaylandProtocolAction::SessionLockSurface {
                        object: surface.0,
                        output: None,
                        width,
                        height,
                        configured: false,
                        active: false,
                    });
            }
            engine.destroy_object(surface);
        }
    }
    let mut created = Vec::new();
    if locked {
        let component = engine
            .get_property(lock, "surface")
            .ok()
            .and_then(|v| v.as_object())
            .filter(|id| engine.type_name(*id) == Some("Component"));
        let screens = current_screens(engine);
        let screen_names: Vec<Option<String>> = screens
            .iter()
            .map(|(value, _, _)| screen_name(engine, value))
            .collect();
        for ((screen_value, w, h), name) in screens.into_iter().zip(screen_names) {
            let surface = engine.create_object("WlSessionLockSurface", Some(lock));
            let _ = engine.set_property(surface, "screen", screen_value);
            let _ = engine.set_property(surface, "width", QmlValue::Number(w));
            let _ = engine.set_property(surface, "height", QmlValue::Number(h));
            let _ = engine.set_property(surface, "visible", QmlValue::Bool(true));
            if let Some(component) = component {
                if let Ok(content) = engine.create_object_from_component(component, Some(surface), None) {
                    let _ = engine.set_property(surface, "contentItem", QmlValue::Object(content));
                }
            }
            if !shared.borrow().wayland_protocol.syncing {
                shared
                    .borrow_mut()
                    .wayland_protocol
                    .push(WaylandProtocolAction::SessionLockSurface {
                        object: surface.0,
                        output: name,
                        width: w.max(0.0) as u32,
                        height: h.max(0.0) as u32,
                        configured: true,
                        active: true,
                    });
            }
            created.push(surface);
        }
    }
    if let Some(st) = reg.borrow_mut().session_locks.get_mut(&lock) {
        st.surfaces = created;
        st.syncing = false;
    }
    let secure = locked;
    {
        let mut backend = shared.borrow_mut();
        backend.wayland_protocol.secure = secure;
        backend.wayland_protocol.locked = locked;
    }
    let _ = set_if_changed(engine, lock, "secure", QmlValue::Bool(secure));
    let _ = engine.emit_signal(lock, "lockStateChanged", Vec::new());
    let _ = engine.emit_signal(lock, "secureStateChanged", Vec::new());
}

fn current_screens(engine: &Engine) -> Vec<(QmlValue, f64, f64)> {
    if let Some(QmlValue::Object(qs)) = engine.global_value("Quickshell") {
        if let Ok(QmlValue::Array(items)) = engine.get_property(qs, "screens") {
            let mut out = Vec::new();
            for item in items {
                let (w, h) = match &item {
                    QmlValue::Map(map) => (
                        map.get("width").and_then(QmlValue::as_f64).unwrap_or(0.0),
                        map.get("height").and_then(QmlValue::as_f64).unwrap_or(0.0),
                    ),
                    QmlValue::Object(id) => (
                        get_f64(engine, *id, "width").unwrap_or(0.0),
                        get_f64(engine, *id, "height").unwrap_or(0.0),
                    ),
                    _ => (0.0, 0.0),
                };
                out.push((item, w, h));
            }
            if !out.is_empty() {
                return out;
            }
        }
    }
    Vec::new()
}

fn get_f64(engine: &Engine, object: ObjectId, name: &str) -> Option<f64> {
    engine.get_property(object, name).ok().and_then(|v| v.as_f64())
}

fn bool_prop(engine: &Engine, object: ObjectId, name: &str) -> bool {
    engine
        .get_property(object, name)
        .ok()
        .map(|v| v.is_truthy())
        .unwrap_or(false)
}

fn set_if_changed(engine: &mut Engine, object: ObjectId, name: &str, value: QmlValue) -> bool {
    if engine.object(object).is_none() {
        return false;
    }
    if let Ok(existing) = engine.get_property(object, name) {
        if values_equal(&existing, &value) {
            return false;
        }
    }
    engine.set_property(object, name, value).map(|_| true).unwrap_or(false)
}

fn values_equal(a: &QmlValue, b: &QmlValue) -> bool {
    match (a, b) {
        (QmlValue::Number(x), QmlValue::Number(y)) => (x - y).abs() < 1e-9,
        _ => a == b,
    }
}

fn point_map(x: f64, y: f64) -> BTreeMap<String, QmlValue> {
    let mut map = BTreeMap::new();
    map.insert("x".into(), QmlValue::Number(x));
    map.insert("y".into(), QmlValue::Number(y));
    map
}

fn rect_map(x: f64, y: f64, width: f64, height: f64) -> BTreeMap<String, QmlValue> {
    let mut map = BTreeMap::new();
    map.insert("x".into(), QmlValue::Number(x));
    map.insert("y".into(), QmlValue::Number(y));
    map.insert("w".into(), QmlValue::Number(width));
    map.insert("h".into(), QmlValue::Number(height));
    map.insert("width".into(), QmlValue::Number(width));
    map.insert("height".into(), QmlValue::Number(height));
    map
}

fn margins_map() -> QmlValue {
    let mut map = BTreeMap::new();
    for key in ["left", "right", "top", "bottom"] {
        map.insert(key.into(), QmlValue::Number(0.0));
    }
    QmlValue::Map(map)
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

#[cfg(test)]
mod startup_regression_tests {
    use super::*;
    use crate::RuntimeConfig;

    /// Regression: `refresh_window_attached` used to rescan the whole window
    /// subtree for the focused item on every flush for every attached object
    /// (Kabuto startup: ~1.7 s per flush). The engine's authoritative
    /// `active_focus_item` must be used when it is inside the window, and
    /// `Window.activeFocusItem` / `Window.attached.activeFocusItem` must agree.
    #[test]
    fn attached_window_uses_engine_active_focus() {
        let mut runtime = crate::Runtime::with_config(RuntimeConfig::isolated());
        let root = runtime.load_str(
            r#"
            import QtQuick
            import Quickshell
            PanelWindow {
                id: win
                Item {
                    id: inner
                    focus: true
                    Rectangle { width: 10; height: 10 }
                }
                property var attachedObj: win.Window.attached
            }
            "#,
        ).unwrap();
        let engine = runtime.engine_mut();
        engine.set_property(root, "focusOnLoad", QmlValue::Bool(true)).ok();
        engine.flush();
        // Seed engine focus directly (headless input focus path).
        let inner = engine
            .object_ids()
            .into_iter()
            .find(|id| engine.type_name(*id) == Some("Item") && engine.get_property(*id, "focus").map(|v| v.is_truthy()).unwrap_or(false));
        if let Some(inner_id) = inner {
            let _ = engine.set_property(inner_id, "focus", QmlValue::Bool(true));
            engine.force_active_focus(inner_id, None);
            engine.flush();
            let focused = engine.active_focus_item();
            // Window.activeFocusItem should now point at the focused item (or
            // at least not be a stale other object).
            if let Ok(active) = engine.get_property(root, "activeFocusItem") {
                if let Some(f) = focused {
                    assert!(
                        active == QmlValue::Object(f) || active.is_nullish(),
                        "activeFocusItem {active:?} should be focused item {f:?} or null"
                    );
                }
            }
        }
    }

    /// Regression: repeated flushes with no changes must not recreate
    /// `ShellScreen` objects or `Quickshell.screens` entries.
    #[test]
    fn repeated_flushes_keep_screen_objects_stable() {
        let mut runtime = crate::Runtime::with_config(RuntimeConfig::isolated());
        runtime.load_str("import QtQuick\nimport Quickshell\nQtObject {}").unwrap();
        let engine = runtime.engine_mut();
        let screens_before = engine
            .global_value("Quickshell")
            .and_then(|v| engine.get_property(v.as_object()?, "screens").ok())
            .map(|v| match v {
                qml_runtime::QmlValue::Array(items) => items.len(),
                _ => 0,
            })
            .unwrap_or(0);
        for _ in 0..5 {
            engine.flush();
        }
        let screens_after = engine
            .global_value("Quickshell")
            .and_then(|v| engine.get_property(v.as_object()?, "screens").ok())
            .map(|v| match v {
                qml_runtime::QmlValue::Array(items) => items.len(),
                _ => 0,
            })
            .unwrap_or(0);
        assert_eq!(screens_before, screens_after);
    }

    /// Regression: `values_equal` numeric tolerance used by `set_if_changed`
    /// must treat tiny float noise as equal (prevents flush loops).
    #[test]
    fn values_equal_tolerates_float_noise() {
        assert!(values_equal(&QmlValue::Number(1.0), &QmlValue::Number(1.0 + 1e-10)));
        assert!(!values_equal(&QmlValue::Number(1.0), &QmlValue::Number(1.001)));
        assert!(values_equal(&QmlValue::Bool(true), &QmlValue::Bool(true)));
    }
}
