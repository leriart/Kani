//! Core Quickshell shell types, the global `Quickshell` singleton and the
//! Kabuto window-spec manifest helper.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;
use std::sync::Mutex;

use kani_shell::window::{
    Anchors, KeyboardInteractivity, Layer, Margins, WindowSpec,
};
use qml_runtime::{BuiltinKind, Engine, ObjectId, QmlValue};
use qml_syntax::PropertyKind;

use crate::state::SharedState;
use crate::types::{add_prop, install_enum, mutate_type, new_type};

pub fn install_quickshell_types(engine: &mut Engine) {
    mutate_type(engine, "Quickshell", |meta| {
        for (name, kind, default) in [
            ("screens", PropertyKind::Var, QmlValue::Array(Vec::new())),
            ("clipboardText", PropertyKind::String, QmlValue::String(String::new())),
            ("Hyprland", PropertyKind::Var, QmlValue::Undefined),
            ("shellDir", PropertyKind::String, QmlValue::String(String::new())),
            ("configDir", PropertyKind::String, QmlValue::String(String::new())),
            ("shellRoot", PropertyKind::String, QmlValue::String(String::new())),
            ("dataDir", PropertyKind::String, QmlValue::String(String::new())),
            ("stateDir", PropertyKind::String, QmlValue::String(String::new())),
            ("cacheDir", PropertyKind::String, QmlValue::String(String::new())),
            ("shellId", PropertyKind::String, QmlValue::String("kani".into())),
            ("processId", PropertyKind::Int, QmlValue::Number(0.0)),
            ("workingDirectory", PropertyKind::String, QmlValue::String(String::new())),
            ("watchFiles", PropertyKind::Bool, QmlValue::Bool(true)),
        ] {
            add_prop(meta, name, kind, default, false);
        }
        for method in [
            "env",
            "hasVersion",
            "hasQtVersion",
            "execDetached",
            "iconPath",
            "hasThemeIcon",
            "shellPath",
            "configPath",
            "dataPath",
            "statePath",
            "cachePath",
            "heldModifiers",
            "reload",
            "inhibitReloadPopup",
            "_retire",
            "GC",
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

    new_type(engine, "Hyprland", |meta| {
        for (name, kind, default) in [
            ("focusedWorkspace", PropertyKind::Var, QmlValue::Undefined),
            ("focusedMonitor", PropertyKind::Var, QmlValue::Undefined),
            ("activeWindow", PropertyKind::Var, QmlValue::Undefined),
            ("workspaces", PropertyKind::Var, QmlValue::Map(BTreeMap::new())),
            ("monitors", PropertyKind::Var, QmlValue::Map(BTreeMap::new())),
            ("clients", PropertyKind::Var, QmlValue::Map(BTreeMap::new())),
            ("toplevels", PropertyKind::Var, QmlValue::Map(BTreeMap::new())),
            ("usingLua", PropertyKind::Bool, QmlValue::Bool(false)),
        ] {
            add_prop(meta, name, kind, default, false);
        }
        for method in ["dispatch", "refresh"] {
            meta.methods.push(qml_runtime::MethodMeta {
                name: method.into(),
                params: vec![],
                description: String::new(),
            });
        }
    });

    mutate_type(engine, "ShellRoot", |meta| {
        add_prop(meta, "name", PropertyKind::String, QmlValue::String(String::new()), false);
        add_prop(meta, "source", PropertyKind::String, QmlValue::String(String::new()), false);
        add_prop(meta, "objectName", PropertyKind::String, QmlValue::String(String::new()), false);
        if meta.default_property.is_none() {
            meta.default_property = Some("data".into());
        }
    });

    mutate_type(engine, "PanelWindow", |meta| {
        for (name, kind, default) in [
            ("screen", PropertyKind::Var, QmlValue::Undefined),
            ("anchors", PropertyKind::Var, QmlValue::Undefined),
            ("margins", PropertyKind::Var, QmlValue::Undefined),
            ("exclusiveZone", PropertyKind::Int, QmlValue::Number(-1.0)),
            ("exclusionMode", PropertyKind::Int, QmlValue::Number(0.0)),
            ("layer", PropertyKind::Int, QmlValue::Number(2.0)),
            ("namespace", PropertyKind::String, QmlValue::String("panel".into())),
            ("color", PropertyKind::Color, QmlValue::String("transparent".into())),
            ("focusable", PropertyKind::Bool, QmlValue::Bool(false)),
            ("visible", PropertyKind::Bool, QmlValue::Bool(true)),
            ("implicitWidth", PropertyKind::Real, QmlValue::Number(0.0)),
            ("implicitHeight", PropertyKind::Real, QmlValue::Number(0.0)),
            ("width", PropertyKind::Real, QmlValue::Number(0.0)),
            ("height", PropertyKind::Real, QmlValue::Number(0.0)),
            ("mask", PropertyKind::Var, QmlValue::Undefined),
            ("aboveWindows", PropertyKind::Var, QmlValue::Bool(true)),
            ("updatesEnabled", PropertyKind::Bool, QmlValue::Bool(true)),
            ("contentItem", PropertyKind::Var, QmlValue::Undefined),
            ("devicePixelRatio", PropertyKind::Real, QmlValue::Number(1.0)),
            ("backingWindowVisible", PropertyKind::Bool, QmlValue::Bool(false)),
            ("surfaceFormat", PropertyKind::Var, QmlValue::Map(BTreeMap::new())),
            ("objectName", PropertyKind::String, QmlValue::String(String::new())),
        ] {
            add_prop(meta, name, kind, default, false);
        }
        if meta.default_property.is_none() {
            meta.default_property = Some("data".into());
        }
    });

    mutate_type(engine, "FloatingWindow", |meta| {
        for (name, kind, default) in [
            ("screen", PropertyKind::Var, QmlValue::Undefined),
            ("title", PropertyKind::String, QmlValue::String(String::new())),
            ("minimumSize", PropertyKind::Var, QmlValue::Undefined),
            ("maximumSize", PropertyKind::Var, QmlValue::Undefined),
            ("x", PropertyKind::Real, QmlValue::Number(0.0)),
            ("y", PropertyKind::Real, QmlValue::Number(0.0)),
            ("width", PropertyKind::Real, QmlValue::Number(0.0)),
            ("height", PropertyKind::Real, QmlValue::Number(0.0)),
            ("visible", PropertyKind::Bool, QmlValue::Bool(false)),
            ("color", PropertyKind::Color, QmlValue::String("transparent".into())),
            ("focusable", PropertyKind::Bool, QmlValue::Bool(true)),
            ("mask", PropertyKind::Var, QmlValue::Undefined),
            ("aboveWindows", PropertyKind::Var, QmlValue::Undefined),
            ("objectName", PropertyKind::String, QmlValue::String(String::new())),
        ] {
            add_prop(meta, name, kind, default, false);
        }
        if meta.default_property.is_none() {
            meta.default_property = Some("data".into());
        }
    });

    mutate_type(engine, "PopupWindow", |meta| {
        for (name, kind, default) in [
            ("screen", PropertyKind::Var, QmlValue::Undefined),
            ("anchorRect", PropertyKind::Var, QmlValue::Undefined),
            ("anchorGravity", PropertyKind::Int, QmlValue::Number(0.0)),
            ("popupGravity", PropertyKind::Int, QmlValue::Number(0.0)),
            ("offset", PropertyKind::Var, QmlValue::Undefined),
            ("color", PropertyKind::Color, QmlValue::String("transparent".into())),
            ("visible", PropertyKind::Bool, QmlValue::Bool(false)),
            ("open", PropertyKind::Bool, QmlValue::Bool(false)),
            ("grabFocus", PropertyKind::Bool, QmlValue::Bool(true)),
            ("parentWindow", PropertyKind::Var, QmlValue::Undefined),
            ("relativeX", PropertyKind::Int, QmlValue::Number(0.0)),
            ("relativeY", PropertyKind::Int, QmlValue::Number(0.0)),
            ("implicitWidth", PropertyKind::Real, QmlValue::Number(0.0)),
            ("implicitHeight", PropertyKind::Real, QmlValue::Number(0.0)),
            ("width", PropertyKind::Real, QmlValue::Number(0.0)),
            ("height", PropertyKind::Real, QmlValue::Number(0.0)),
            ("mask", PropertyKind::Var, QmlValue::Undefined),
            ("objectName", PropertyKind::String, QmlValue::String(String::new())),
        ] {
            add_prop(meta, name, kind, default, false);
        }
        if meta.default_property.is_none() {
            meta.default_property = Some("data".into());
        }
    });

    // Quickshell Variants behaves as a delegate container for one instance per
    // model item (Kabuto uses it with `model: Quickshell.screens`).
    mutate_type(engine, "Variants", |meta| {
        meta.builtin = BuiltinKind::Repeater;
        meta.default_property = Some("delegate".into());
        for (name, kind, default, readonly) in [
            ("model", PropertyKind::Var, QmlValue::Array(Vec::new()), false),
            ("delegate", PropertyKind::Var, QmlValue::Undefined, false),
            ("currentIndex", PropertyKind::Int, QmlValue::Number(-1.0), false),
            ("availableWidth", PropertyKind::Real, QmlValue::Number(0.0), false),
            ("count", PropertyKind::Int, QmlValue::Number(0.0), true),
            ("instances", PropertyKind::List, QmlValue::Array(Vec::new()), true),
        ] {
            add_prop(meta, name, kind, default, readonly);
        }
        for signal in [
            "currentIndexChanged",
            "countChanged",
            "modelChanged",
            "instancesChanged",
        ] {
            if !meta.signals.iter().any(|s| s.name == signal) {
                meta.signals.push(qml_runtime::SignalMeta {
                    name: signal.into(),
                    params: vec![],
                });
            }
        }
        if !meta.methods.iter().any(|m| m.name == "itemAt") {
            meta.methods.push(qml_runtime::MethodMeta {
                name: "itemAt".into(),
                params: vec!["index".into()],
                description: "Return the instantiated delegate at index".into(),
            });
        }
    });

    new_type(engine, "ObjectModel", |meta| {
        meta.builtin = BuiltinKind::ObjectModel;
        add_prop(meta, "values", PropertyKind::List, QmlValue::Array(Vec::new()), true);
        for signal in [
            "valuesChanged",
            "objectInsertedPre",
            "objectInsertedPost",
            "objectRemovedPre",
            "objectRemovedPost",
        ] {
            let params: &[&str] = if signal == "valuesChanged" {
                &[]
            } else {
                &["object", "index"]
            };
            meta.signals.push(qml_runtime::SignalMeta {
                name: signal.into(),
                params: params.iter().map(|value| value.to_string()).collect(),
            });
        }
        meta.methods.push(qml_runtime::MethodMeta {
            name: "indexOf".into(),
            params: vec!["object".into()],
            description: "Return the index of an object".into(),
        });
    });
    new_type(engine, "UntypedObjectModel", |meta| {
        meta.builtin = BuiltinKind::ObjectModel;
        add_prop(meta, "values", PropertyKind::List, QmlValue::Array(Vec::new()), true);
        for signal in [
            "valuesChanged",
            "objectInsertedPre",
            "objectInsertedPost",
            "objectRemovedPre",
            "objectRemovedPost",
        ] {
            let params: &[&str] = if signal == "valuesChanged" {
                &[]
            } else {
                &["object", "index"]
            };
            meta.signals.push(qml_runtime::SignalMeta {
                name: signal.into(),
                params: params.iter().map(|value| value.to_string()).collect(),
            });
        }
        meta.methods.push(qml_runtime::MethodMeta {
            name: "indexOf".into(),
            params: vec!["object".into()],
            description: "Return the index of an object".into(),
        });
    });

    new_type(engine, "ScriptModel", |meta| {
        meta.builtin = BuiltinKind::ScriptModel;
        add_prop(meta, "values", PropertyKind::Var, QmlValue::Array(Vec::new()), false);
        add_prop(meta, "objectProp", PropertyKind::String, QmlValue::String(String::new()), false);
        add_prop(meta, "comparisonMode", PropertyKind::Int, QmlValue::Number(1.0), false);
        for signal in ["valuesChanged", "objectPropChanged", "comparisonModeChanged"] {
            meta.signals.push(qml_runtime::SignalMeta {
                name: signal.into(),
                params: vec![],
            });
        }
        meta.methods.push(qml_runtime::MethodMeta {
            name: "rowCount".into(),
            params: vec![],
            description: "Return the number of rows".into(),
        });
    });

    install_enum(engine, "ObjectComparison", &[("Identity", 0.0), ("Structure", 1.0)]);

    new_type(engine, "Region", |meta| {
        for (name, kind, default) in [
            ("x", PropertyKind::Real, QmlValue::Number(0.0)),
            ("y", PropertyKind::Real, QmlValue::Number(0.0)),
            ("width", PropertyKind::Real, QmlValue::Number(0.0)),
            ("height", PropertyKind::Real, QmlValue::Number(0.0)),
            ("intersection", PropertyKind::Int, QmlValue::Number(0.0)),
            ("item", PropertyKind::Var, QmlValue::Undefined),
            ("rects", PropertyKind::List, QmlValue::Array(Vec::new())),
            ("objectName", PropertyKind::String, QmlValue::String(String::new())),
        ] {
            add_prop(meta, name, kind, default, false);
        }
    });

    mutate_type(engine, "IpcHandler", |meta| {
        add_prop(meta, "target", PropertyKind::String, QmlValue::String(String::new()), false);
        add_prop(meta, "enabled", PropertyKind::Bool, QmlValue::Bool(true), false);
        add_prop(meta, "objectName", PropertyKind::String, QmlValue::String(String::new()), false);
        if !meta.methods.iter().any(|m| m.name == "describe") {
            meta.methods.push(qml_runtime::MethodMeta {
                name: "describe".into(),
                params: vec![],
                description: "Describe registered IPC functions".into(),
            });
        }
    });

    new_type(engine, "Singleton", |meta| {
        add_prop(meta, "objectName", PropertyKind::String, QmlValue::String(String::new()), false);
        add_prop(meta, "data", PropertyKind::List, QmlValue::Array(Vec::new()), false);
        meta.default_property = Some("data".into());
    });

    new_type(engine, "Scope", |meta| {
        add_prop(meta, "reloadableId", PropertyKind::String, QmlValue::String(String::new()), false);
        add_prop(meta, "children", PropertyKind::List, QmlValue::Array(Vec::new()), false);
        add_prop(meta, "data", PropertyKind::List, QmlValue::Array(Vec::new()), false);
        meta.default_property = Some("data".into());
    });
    new_type(engine, "ShellScreen", |meta| {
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
    });
    for name in ["PanelAnchors", "PanelMargins"] {
        new_type(engine, name, |meta| {
            for prop in ["left", "right", "top", "bottom"] {
                add_prop(meta, prop, PropertyKind::Int, QmlValue::Number(0.0), false);
            }
        });
    }
    new_type(engine, "ProxyWindowBase", |meta| {
        for (name, kind, default) in [
            ("visible", PropertyKind::Bool, QmlValue::Bool(true)),
            ("implicitWidth", PropertyKind::Int, QmlValue::Number(100.0)),
            ("implicitHeight", PropertyKind::Int, QmlValue::Number(100.0)),
            ("width", PropertyKind::Int, QmlValue::Number(0.0)),
            ("height", PropertyKind::Int, QmlValue::Number(0.0)),
            ("devicePixelRatio", PropertyKind::Real, QmlValue::Number(1.0)),
            ("screen", PropertyKind::Var, QmlValue::Undefined),
            ("color", PropertyKind::Color, QmlValue::String("white".into())),
            ("mask", PropertyKind::Var, QmlValue::Null),
            ("updatesEnabled", PropertyKind::Bool, QmlValue::Bool(true)),
            ("contentItem", PropertyKind::Var, QmlValue::Undefined),
        ] {
            add_prop(meta, name, kind, default, false);
        }
    });
    new_type(engine, "QsMenuHandle", |meta| {
        add_prop(meta, "menu", PropertyKind::Var, QmlValue::Null, false);
    });
    new_type(engine, "QsMenuButtonType", |meta| {
        meta.builtin = BuiltinKind::Generic;
    });
    new_type(engine, "ScreenCorner", |meta| {
        for (name, kind, default) in [
            ("corner", PropertyKind::String, QmlValue::String("topLeft".into())),
            ("size", PropertyKind::Int, QmlValue::Number(20.0)),
            ("color", PropertyKind::Color, QmlValue::String("black".into())),
            ("radius", PropertyKind::Real, QmlValue::Number(0.0)),
        ] {
            add_prop(meta, name, kind, default, false);
        }
    });
    new_type(engine, "Toplevel", |meta| {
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
        ] {
            add_prop(meta, name, kind, default, false);
        }
    });
    new_type(engine, "ToplevelManager", |meta| {
        add_prop(meta, "toplevels", PropertyKind::Var, QmlValue::Map(BTreeMap::new()), true);
        add_prop(meta, "activeToplevel", PropertyKind::Var, QmlValue::Undefined, true);
    });
    new_type(engine, "BackgroundEffect", |meta| {
        add_prop(meta, "blurRegion", PropertyKind::Var, QmlValue::Undefined, false);
        add_prop(meta, "enabled", PropertyKind::Bool, QmlValue::Bool(false), false);
    });

    install_enum(
        engine,
        "WlrLayer",
        &[
            ("Background", 0.0),
            ("Bottom", 1.0),
            ("Top", 2.0),
            ("Overlay", 3.0),
        ],
    );
    install_enum(
        engine,
        "WlrKeyboardFocus",
        &[("None", 0.0), ("Exclusive", 1.0), ("OnDemand", 2.0)],
    );
}

fn xdg_dir(env: &dyn Fn(&str) -> Option<String>, variable: &str, home_suffix: &str) -> String {
    if let Some(value) = env(variable) {
        let trimmed = value.trim();
        if !trimmed.is_empty() {
            return trimmed.trim_end_matches('/').to_string();
        }
    }
    if let Some(home) = env("HOME") {
        let trimmed = home.trim();
        if !trimmed.is_empty() {
            return format!("{}/{}", trimmed.trim_end_matches('/'), home_suffix);
        }
    }
    String::new()
}

fn join_quickshell_path(base: &str, path: &str) -> String {
    if base.is_empty() {
        return path.to_string();
    }
    if path.is_empty() {
        return base.to_string();
    }
    if path.starts_with('/') {
        return path.to_string();
    }
    format!("{}/{}", base.trim_end_matches('/'), path.trim_start_matches('/'))
}

fn resolve_icon_path(
    icons: &BTreeMap<String, String>,
    search_paths: &[std::path::PathBuf],
    name: &str,
    check: bool,
) -> Option<String> {
    if name.is_empty() {
        return None;
    }
    if let Some(path) = icons.get(name) {
        return Some(path.clone());
    }
    if let Some(rest) = name.strip_prefix("file://") {
        let path = if rest.starts_with('/') {
            rest.to_string()
        } else {
            format!("/{rest}")
        };
        if !check || std::path::Path::new(&path).is_file() {
            return Some(name.to_string());
        }
        if let Some(guessed) = guess_icon_extension(&path) {
            return Some(guessed);
        }
        return None;
    }
    if name.starts_with('/') {
        if !check {
            return Some(name.to_string());
        }
        if std::path::Path::new(name).is_file() {
            return Some(name.to_string());
        }
        return guess_icon_extension(name);
    }
    if !search_paths.is_empty() {
        if let Some(found) = find_theme_icon_in_paths(search_paths, name, 48) {
            return Some(found.to_string_lossy().into_owned());
        }
    }
    None
}

/// Lazily built per-search-paths icon index.
///
/// `Quickshell.iconPath`/`hasThemeIcon` are called from QML bindings for
/// every icon candidate of every component instance, and each call used to
/// recursively walk every icon-theme directory on disk (tens of thousands
/// of files) just to find one stem. The first lookup for a given
/// search-path set now walks the trees once and indexes every candidate
/// file by lower-cased stem in walk order; lookups then pick the same
/// best-scored entry the per-call walk would have chosen (identical
/// scoring and `<=` tie-breaking). The index is keyed by the exact
/// search-path slice, so a different config simply rebuilds it.
struct ThemeIconIndex {
    search_paths: Vec<std::path::PathBuf>,
    /// Lower-cased file stem -> candidate paths in original walk order.
    by_stem: BTreeMap<String, Vec<std::path::PathBuf>>,
}

static THEME_ICON_INDEX: Mutex<Option<ThemeIconIndex>> = Mutex::new(None);

fn theme_icon_stem(name: &str) -> &str {
    const EXTS: &[&str] = &["svg", "png", "webp", "jpg", "jpeg", "xpm"];
    match name.rsplit_once('.') {
        Some((stem, ext)) if EXTS.iter().any(|e| e.eq_ignore_ascii_case(ext)) => stem,
        _ => name,
    }
}

/// Score a candidate exactly as the original per-call walk did.
fn theme_icon_candidate_score(path: &std::path::Path, size: u32) -> i64 {
    let mut score = 0i64;
    for component in path.components() {
        let comp = component.as_os_str().to_string_lossy().to_ascii_lowercase();
        if comp == "scalable" {
            score = score.max(120);
        } else if let Some((w, h)) = comp.split_once('x') {
            if let (Ok(w), Ok(h)) = (w.parse::<i64>(), h.parse::<i64>()) {
                score = score.max(300 - ((w - size as i64).abs() + (h - size as i64).abs()) * 4);
            }
        }
    }
    -score
}

fn collect_theme_icon_candidates(
    dir: &std::path::Path,
    depth: u32,
    by_stem: &mut BTreeMap<String, Vec<std::path::PathBuf>>,
) {
    const EXTS: &[&str] = &["svg", "png", "webp", "jpg", "jpeg", "xpm"];
    if depth > 8 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            collect_theme_icon_candidates(&path, depth + 1, by_stem);
        } else if file_type.is_file() || file_type.is_symlink() {
            let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
                continue;
            };
            if !EXTS.iter().any(|known| known.eq_ignore_ascii_case(ext)) {
                continue;
            }
            let Some(file_stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            by_stem
                .entry(file_stem.to_ascii_lowercase())
                .or_default()
                .push(path);
        }
    }
}

fn find_theme_icon_in_paths(
    search_paths: &[std::path::PathBuf],
    name: &str,
    size: u32,
) -> Option<std::path::PathBuf> {
    if search_paths.is_empty() {
        return None;
    }
    let stem_lower = theme_icon_stem(name).to_ascii_lowercase();
    // Fast path: borrow the built index (if it matches) without walking.
    {
        if let Ok(guard) = THEME_ICON_INDEX.lock() {
            if let Some(index) = guard.as_ref() {
                if index.search_paths.as_slice() == search_paths {
                    return index
                        .by_stem
                        .get(&stem_lower)
                        .and_then(|candidates| {
                            let mut best: Option<(i64, std::path::PathBuf)> = None;
                            for path in candidates {
                                let score = theme_icon_candidate_score(path, size);
                                if best.as_ref().is_none_or(|(best_score, _)| score <= *best_score) {
                                    best = Some((score, path.clone()));
                                }
                            }
                            best.map(|(_, path)| path)
                        });
                }
            }
        }
    }
    // Slow path: build the index for this search-path set (single walk of
    // every root, in the same order the per-call walk visited them).
    let mut by_stem: BTreeMap<String, Vec<std::path::PathBuf>> = BTreeMap::new();
    for root in search_paths {
        collect_theme_icon_candidates(root, 0, &mut by_stem);
    }
    let found = by_stem.get(&stem_lower).and_then(|candidates| {
        let mut best: Option<(i64, std::path::PathBuf)> = None;
        for path in candidates {
            let score = theme_icon_candidate_score(path, size);
            if best.as_ref().is_none_or(|(best_score, _)| score <= *best_score) {
                best = Some((score, path.clone()));
            }
        }
        best.map(|(_, path)| path)
    });
    if let Ok(mut guard) = THEME_ICON_INDEX.lock() {
        let current_paths = guard.as_ref().map(|index| index.search_paths.as_slice());
        if current_paths != Some(search_paths) {
            *guard = Some(ThemeIconIndex {
                search_paths: search_paths.to_vec(),
                by_stem,
            });
        }
    }
    found
}

fn guess_icon_extension(path: &str) -> Option<String> {
    let candidate = std::path::Path::new(path);
    if candidate.is_file() {
        return Some(path.to_string());
    }
    let has_known_ext = candidate
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "png" | "svg" | "xpm" | "jpg" | "jpeg" | "webp"
            )
        });
    if has_known_ext {
        return None;
    }
    for suffix in [".png", ".svg", ".xpm", ".jpg", ".jpeg", ".webp"] {
        let with_ext = format!("{path}{suffix}");
        if std::path::Path::new(&with_ext).is_file() {
            return Some(with_ext);
        }
    }
    None
}

pub(crate) fn install_quickshell_singleton(
    engine: &mut Engine,
    shared: SharedState,
) -> (ObjectId, ObjectId) {
    let quickshell = engine.create_object("Quickshell", None);
    let hyprland = engine.create_object("Hyprland", None);
    let screens = shared.borrow().screens_qml();
    let clipboard = shared.borrow().clipboard.clone();
    let _ = engine.set_property(quickshell, "screens", screens);
    let _ = engine.set_property(quickshell, "clipboardText", QmlValue::String(clipboard));
    let _ = engine.set_property(quickshell, "Hyprland", QmlValue::Object(hyprland));
    {
        let state = shared.borrow();
        if state.config.read_process_env {
            let env = |name: &str| state.env(name);
            let config_dir = xdg_dir(&env, "XDG_CONFIG_HOME", ".config");
            let data_dir = xdg_dir(&env, "XDG_DATA_HOME", ".local/share");
            let state_dir = xdg_dir(&env, "XDG_STATE_HOME", ".local/state");
            let cache_dir = xdg_dir(&env, "XDG_CACHE_HOME", ".cache");
            let working_dir = std::env::current_dir()
                .map(|path| path.to_string_lossy().into_owned())
                .unwrap_or_default();
            let _ = engine.set_property(quickshell, "configDir", QmlValue::String(config_dir));
            let _ = engine.set_property(quickshell, "dataDir", QmlValue::String(data_dir));
            let _ = engine.set_property(quickshell, "stateDir", QmlValue::String(state_dir));
            let _ = engine.set_property(quickshell, "cacheDir", QmlValue::String(cache_dir));
            let _ = engine.set_property(
                quickshell,
                "workingDirectory",
                QmlValue::String(working_dir),
            );
            let _ = engine.set_property(
                quickshell,
                "processId",
                QmlValue::Number(std::process::id() as f64),
            );
        }
    }
    engine.install_singleton("Quickshell", quickshell);
    engine.install_singleton("Hyprland", hyprland);

    {
        let shared = shared.clone();
        engine.register_native_method(quickshell, "env", move |_engine, _object, args| {
            let name = args.first().map(QmlValue::to_js_string).unwrap_or_default();
            Ok(match shared.borrow().env(&name) {
                Some(value) => QmlValue::String(value),
                None => QmlValue::String(String::new()),
            })
        });
    }
    {
        let shared = shared.clone();
        engine.register_native_method(
            quickshell,
            "hasVersion",
            move |_engine, _object, args| {
                let major = args.first().and_then(QmlValue::as_f64).unwrap_or(0.0) as u32;
                let minor = args.get(1).and_then(QmlValue::as_f64).unwrap_or(0.0) as u32;
                let features: Vec<String> = match args.get(2) {
                    Some(QmlValue::Array(items)) => {
                        items.iter().map(QmlValue::to_js_string).collect()
                    }
                    Some(QmlValue::String(text)) if !text.is_empty() => vec![text.clone()],
                    _ => Vec::new(),
                };
                let state = shared.borrow();
                let (vmaj, vmin, _) = state.config.version;
                let version_ok = (vmaj, vmin) >= (major, minor);
                let features_ok = features
                    .iter()
                    .all(|feature| state.config.features.iter().any(|f| f == feature));
                Ok(QmlValue::Bool(version_ok && features_ok))
            },
        );
    }
    {
        let shared = shared.clone();
        engine.register_native_method(quickshell, "execDetached", move |_engine, _object, args| {
            let command = match args.first() {
                Some(QmlValue::Array(items)) => {
                    items.iter().map(QmlValue::to_js_string).collect::<Vec<_>>()
                }
                Some(QmlValue::String(text)) => text
                    .split_whitespace()
                    .map(str::to_string)
                    .collect::<Vec<_>>(),
                _ => Vec::new(),
            };
            if !command.is_empty() {
                let real = shared.borrow().config.allow_real_processes;
                shared.borrow_mut().exec_log.push(command.clone());
                if real {
                    let _ = crate::io::spawn_detached_command(&command);
                }
            }
            Ok(QmlValue::Undefined)
        });
    }
    {
        let shared = shared.clone();
        engine.register_native_method(quickshell, "iconPath", move |_engine, _object, args| {
            let raw = args.first().map(QmlValue::to_js_string).unwrap_or_default();
            let name = raw.trim().to_string();
            let second = args.get(1);
            let check = matches!(second, Some(QmlValue::Bool(true)));
            let file_fallback = match second {
                Some(QmlValue::String(fallback)) => Some(fallback.clone()),
                _ => None,
            };
            let resolved = {
                let state = shared.borrow();
                resolve_icon_path(
                    &state.config.icons,
                    &state.config.icon_search_paths,
                    &name,
                    check,
                )
            };
            if let Some(path) = resolved {
                return Ok(QmlValue::String(path));
            }
            if let Some(fallback) = file_fallback {
                if fallback.is_empty() {
                    return Ok(QmlValue::String(String::new()));
                }
                let fallback_resolved = {
                    let state = shared.borrow();
                    resolve_icon_path(
                        &state.config.icons,
                        &state.config.icon_search_paths,
                        fallback.trim(),
                        false,
                    )
                };
                return Ok(QmlValue::String(
                    fallback_resolved.unwrap_or(fallback),
                ));
            }
            // Both the `(icon, check)` and plain `(icon)` overloads return an
            // empty string when the icon cannot be resolved; never leak the
            // boolean argument as "true"/"false".
            Ok(QmlValue::String(String::new()))
        });
    }
    {
        let shared = shared.clone();
        engine.register_native_method(quickshell, "hasThemeIcon", move |_engine, _object, args| {
            let name = args.first().map(QmlValue::to_js_string).unwrap_or_default();
            let found = {
                let state = shared.borrow();
                state.config.icons.contains_key(&name)
                    || find_theme_icon_in_paths(&state.config.icon_search_paths, &name, 48)
                        .is_some()
            };
            Ok(QmlValue::Bool(found))
        });
    }
    for method in [
        "_retire",
        "GC",
        "reload",
        "inhibitReloadPopup",
        "heldModifiers",
    ] {
        engine.register_native_method(quickshell, method, |_engine, _object, _args| {
            Ok(QmlValue::Undefined)
        });
    }
    engine.register_native_method(quickshell, "hasQtVersion", |_engine, _object, args| {
        let major = args.first().and_then(QmlValue::as_f64).unwrap_or(0.0) as u32;
        let minor = args.get(1).and_then(QmlValue::as_f64).unwrap_or(0.0) as u32;
        Ok(QmlValue::Bool((6, 12) >= (major, minor)))
    });
    for (method, dir_prop) in [
        ("shellPath", "shellDir"),
        ("configPath", "configDir"),
        ("dataPath", "dataDir"),
        ("statePath", "stateDir"),
        ("cachePath", "cacheDir"),
    ] {
        engine.register_native_method(quickshell, method, move |engine, object, args| {
            let path = args.first().map(QmlValue::to_js_string).unwrap_or_default();
            let base = match engine.get_property(object, dir_prop) {
                Ok(QmlValue::String(base)) => base,
                _ => String::new(),
            };
            Ok(QmlValue::String(join_quickshell_path(&base, &path)))
        });
    }
    {
        let initial_root = engine
            .shell_root()
            .map(|path| path.to_string_lossy().into_owned())
            .unwrap_or_default();
        let _ = engine.set_property(
            quickshell,
            "shellDir",
            QmlValue::String(initial_root.clone()),
        );
        let _ = engine.set_property(
            quickshell,
            "shellRoot",
            QmlValue::String(initial_root.clone()),
        );
        let last_root = Rc::new(RefCell::new(Some(initial_root)));
        engine.register_native_flush_hook(move |engine| {
            let root = engine
                .shell_root()
                .map(|path| path.to_string_lossy().into_owned())
                .unwrap_or_default();
            if *last_root.borrow() == Some(root.clone()) {
                return;
            }
            *last_root.borrow_mut() = Some(root.clone());
            let _ = engine.set_property(quickshell, "shellDir", QmlValue::String(root.clone()));
            let _ = engine.set_property(quickshell, "shellRoot", QmlValue::String(root));
        });
    }
    engine.register_native_property_listener(
        quickshell,
        "clipboardText",
        move |_engine, _object, _name, value| {
            shared.borrow_mut().clipboard = value.to_js_string();
        },
    );
    for method in ["dispatch", "refresh"] {
        engine.register_native_method(hyprland, method, |_engine, _object, _args| {
            Ok(QmlValue::Undefined)
        });
    }
    engine.install_native_function("GC", |_engine, _args| Ok(QmlValue::Undefined));
    engine.install_native_function("gc", |_engine, _args| Ok(QmlValue::Undefined));
    (quickshell, hyprland)
}

// ---------------------------------------------------------------------------
// Variants selection hook
// ---------------------------------------------------------------------------

fn variant_option_matches(item: &QmlValue, available_width: f64) -> bool {
    let QmlValue::Map(map) = item else {
        return true;
    };
    let available = map
        .get("available")
        .map(QmlValue::is_truthy)
        .unwrap_or(true);
    if !available {
        return false;
    }
    let min = map
        .get("minWidth")
        .or_else(|| map.get("min_width"))
        .and_then(QmlValue::as_f64);
    let max = map
        .get("maxWidth")
        .or_else(|| map.get("max_width"))
        .and_then(QmlValue::as_f64);
    let width = if available_width <= 0.0 {
        0.0
    } else {
        available_width
    };
    min.is_none_or(|min| width >= min) && max.is_none_or(|max| width <= max)
}

fn variant_model_items(engine: &Engine, model: &QmlValue) -> Vec<QmlValue> {
    match model {
        QmlValue::Array(items) => items.clone(),
        QmlValue::Map(map) => map
            .get("values")
            .or_else(|| map.get("items"))
            .and_then(|value| value.as_array())
            .map(|items| items.to_vec())
            .unwrap_or_default(),
        QmlValue::Object(id) => match engine.get_property(*id, "values") {
            Ok(QmlValue::Array(items)) => items,
            Ok(QmlValue::Map(map)) => map
                .get("values")
                .and_then(|value| value.as_array())
                .map(|items| items.to_vec())
                .unwrap_or_default(),
            _ => Vec::new(),
        },
        QmlValue::Number(value) if value.is_finite() => {
            let count = value.max(0.0) as usize;
            (0..count)
                .map(|index| QmlValue::Number(index as f64))
                .collect()
        }
        _ => Vec::new(),
    }
}

fn recompute_variant(engine: &mut Engine, object: ObjectId, shared: &SharedState) {
    let model = engine
        .get_property(object, "model")
        .unwrap_or(QmlValue::Undefined);
    let width = engine
        .get_property(object, "availableWidth")
        .ok()
        .and_then(|value| value.as_f64())
        .unwrap_or(0.0);
    let items = variant_model_items(engine, &model);
    let count = items.len();
    let mut selected = if count == 0 { -1i64 } else { 0i64 };
    if count > 0 {
        let selectable = match &model {
            QmlValue::Number(_) => false,
            QmlValue::Array(_) => true,
            _ => items.iter().any(|item| matches!(item, QmlValue::Map(_))),
        };
        if selectable {
            if let Some(index) = items
                .iter()
                .rposition(|item| variant_option_matches(item, width))
            {
                selected = index as i64;
            } else {
                selected = 0;
            }
        }
    }
    let previous = engine
        .get_property(object, "currentIndex")
        .ok()
        .and_then(|value| value.as_f64())
        .map(|value| value as i64)
        .unwrap_or(-1);
    if previous != selected {
        let _ = engine.set_property(
            object,
            "currentIndex",
            QmlValue::Number(selected as f64),
        );
        let _ = engine.emit_signal(object, "currentIndexChanged", vec![]);
    }
    let mut state = shared.borrow_mut().variants.remove(&object).unwrap_or_default();
    state.current_index = selected;
    state.available_width = width;
    shared.borrow_mut().variants.insert(object, state);
}

pub(crate) fn register_variants_hooks(engine: &mut Engine, shared: SharedState) {
    engine.register_native_factory("Variants", move |engine, object| {
        {
            let shared = shared.clone();
            engine.register_native_property_listener(
                object,
                "model",
                move |engine, object, _name, _value| {
                    recompute_variant(engine, object, &shared);
                },
            );
        }
        {
            let shared = shared.clone();
            engine.register_native_property_listener(
                object,
                "availableWidth",
                move |engine, object, _name, _value| {
                    recompute_variant(engine, object, &shared);
                },
            );
        }
        {
            let shared = shared.clone();
            engine.register_native_method(object, "select", move |engine, object, _args| {
                recompute_variant(engine, object, &shared);
                Ok(QmlValue::Undefined)
            });
        }
    });
}

// ---------------------------------------------------------------------------
// Manifest
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowKind {
    Panel,
    Floating,
    Popup,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ManifestWindow {
    pub object: ObjectId,
    pub kind: WindowKind,
    pub type_name: String,
    pub role: String,
    pub id_name: Option<String>,
    pub spec: WindowSpec,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct RuntimeManifest {
    pub windows: Vec<ManifestWindow>,
    pub object_count: usize,
    pub type_counts: BTreeMap<String, usize>,
}

impl RuntimeManifest {
    /// Windows with the roles required by the minimal Kabuto layout
    /// (`bar`, `dock`, `wallpaper`, `corners`, `notch`) in deterministic order.
    pub fn kabuto_minimum(&self) -> Vec<ManifestWindow> {
        self.windows
            .iter()
            .filter(|window| {
                matches!(
                    window.role.as_str(),
                    "bar" | "dock" | "wallpaper" | "corners" | "notch"
                )
            })
            .cloned()
            .collect()
    }

    pub fn windows_for_role<'a>(&'a self, role: &'a str) -> impl Iterator<Item = &'a ManifestWindow> {
        self.windows.iter().filter(move |window| window.role == role)
    }
}

fn value_f64(engine: &Engine, object: ObjectId, name: &str) -> Option<f64> {
    engine
        .get_property(object, name)
        .ok()
        .and_then(|value| value.as_f64())
}

fn value_bool(engine: &Engine, object: ObjectId, name: &str) -> Option<bool> {
    engine
        .get_property(object, name)
        .ok()
        .map(|value| value.is_truthy())
}

fn value_string(engine: &Engine, object: ObjectId, name: &str) -> String {
    match engine.get_property(object, name) {
        Ok(QmlValue::String(text)) => text,
        Ok(value) => value.to_js_string(),
        Err(_) => String::new(),
    }
}

fn group_value(engine: &Engine, owner: ObjectId, group: &str, name: &str) -> Option<QmlValue> {
    let group_id = engine.group_object(owner, group)?;
    engine.get_property(group_id, name).ok()
}

fn read_anchors(engine: &Engine, object: ObjectId) -> Anchors {
    let prop = |name: &str| {
        group_value(engine, object, "anchors", name)
            .map(|value| value.is_truthy())
            .unwrap_or(false)
    };
    Anchors {
        top: prop("top"),
        bottom: prop("bottom"),
        left: prop("left"),
        right: prop("right"),
    }
}

fn read_margins(engine: &Engine, object: ObjectId) -> Margins {
    let from_group = |name: &str| {
        group_value(engine, object, "margins", name).and_then(|value| value.as_f64())
    };
    let from_prop = |name: &str| {
        engine
            .get_property(object, "margins")
            .ok()
            .and_then(|value| match value {
                QmlValue::Map(map) => map.get(name).and_then(QmlValue::as_f64),
                QmlValue::Object(id) => engine.get_property(id, name).ok().and_then(|v| v.as_f64()),
                _ => None,
            })
    };
    let get = |name: &str| from_group(name).or_else(|| from_prop(name)).unwrap_or(0.0) as i32;
    Margins {
        top: get("top"),
        bottom: get("bottom"),
        left: get("left"),
        right: get("right"),
    }
}

fn read_screen_name(engine: &Engine, object: ObjectId) -> Option<String> {
    match engine.get_property(object, "screen").ok()? {
        QmlValue::Undefined | QmlValue::Null => None,
        QmlValue::String(name) if name.is_empty() => None,
        QmlValue::String(name) => Some(name),
        QmlValue::Map(map) => map
            .get("name")
            .map(QmlValue::to_js_string)
            .filter(|name| !name.is_empty()),
        QmlValue::Object(id) => engine
            .get_property(id, "name")
            .ok()
            .map(|value| value.to_js_string())
            .filter(|name| !name.is_empty()),
        other => Some(other.to_js_string()),
    }
}

fn classify_role(engine: &Engine, object: ObjectId, namespace: &str) -> String {
    if let Some(obj) = engine.object(object) {
        if let Some(name) = &obj.component_name {
            let role = match name.as_str() {
                "WallpaperLayer" => Some("wallpaper"),
                "DesktopVisualizer" => Some("visualizer"),
                "Bar" | "BarDockPanel" => Some("bar"),
                "Dock" | "IntegratedDock" => Some("dock"),
                "ScreenCorners" | "CornerStrip" => Some("corners"),
                "WindowNotch" => Some("notch"),
                "OsdWindow" => Some("osd"),
                "ReCoreCrt" => Some("crt"),
                "AppMenu" => Some("appmenu"),
                "SecondMenu" => Some("secondmenu"),
                "PowerMenu" => Some("powermenu"),
                "TrayMenu" => Some("traymenu"),
                "BarPopup" => Some("barpopup"),
                "DockMenu" => Some("dockmenu"),
                "IconTooltip" => Some("tooltip"),
                "WindowSwitcher" => Some("windowswitcher"),
                "CornerTrigger" => Some("cornertrigger"),
                _ => None,
            };
            if let Some(role) = role {
                return role.to_string();
            }
        }
    }
    match namespace {
        "wallpaper" => "wallpaper".into(),
        "dock" | "panel" => "panel".into(),
        "notification" => "notification".into(),
        "utility" => "utility".into(),
        other if !other.is_empty() => other.to_string(),
        _ => "window".into(),
    }
}

fn build_window_entry(
    engine: &Engine,
    object: ObjectId,
    kind: WindowKind,
) -> Option<ManifestWindow> {
    let type_name = engine.type_name(object)?.to_string();
    let namespace = group_value(engine, object, "WlrLayershell", "namespace")
        .map(|value| value.to_js_string())
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| {
            let value = value_string(engine, object, "namespace");
            if value.is_empty() {
                match kind {
                    WindowKind::Panel => "panel".to_string(),
                    WindowKind::Floating => "floating".to_string(),
                    WindowKind::Popup => "popup".to_string(),
                }
            } else {
                value
            }
        });
    let layer_value = group_value(engine, object, "WlrLayershell", "layer")
        .and_then(|value| value.as_f64())
        .or_else(|| value_f64(engine, object, "layer"));
    let layer = match layer_value.map(|value| value as i32) {
        Some(0) => Layer::Background,
        Some(1) => Layer::Bottom,
        Some(2) => Layer::Top,
        Some(3) => Layer::Overlay,
        _ => match kind {
            WindowKind::Panel => Layer::Top,
            WindowKind::Floating | WindowKind::Popup => Layer::Overlay,
        },
    };
    let keyboard = match group_value(engine, object, "WlrLayershell", "keyboardFocus")
        .and_then(|value| value.as_f64())
        .map(|value| value as i32)
    {
        Some(1) => KeyboardInteractivity::Exclusive,
        Some(2) => KeyboardInteractivity::OnDemand,
        _ => KeyboardInteractivity::None,
    };
    let width = value_f64(engine, object, "implicitWidth")
        .filter(|value| *value > 0.0)
        .or_else(|| value_f64(engine, object, "width"))
        .unwrap_or(0.0);
    let height = value_f64(engine, object, "implicitHeight")
        .filter(|value| *value > 0.0)
        .or_else(|| value_f64(engine, object, "height"))
        .unwrap_or(0.0);
    let size = if width > 0.0 || height > 0.0 {
        Some((width.max(0.0) as u32, height.max(0.0) as u32))
    } else {
        None
    };
    let exclusive_zone = value_f64(engine, object, "exclusiveZone")
        .map(|value| value as i32)
        .filter(|value| *value != -1);
    let visible = value_bool(engine, object, "visible").unwrap_or(true);
    let focusable = value_bool(engine, object, "focusable").unwrap_or(matches!(kind, WindowKind::Floating));
    let background = value_string(engine, object, "color");
    let output = read_screen_name(engine, object);
    let anchors = read_anchors(engine, object);
    let mut margins = read_margins(engine, object);
    if kind == WindowKind::Floating {
        margins = Margins {
            top: value_f64(engine, object, "y").unwrap_or(0.0) as i32,
            bottom: 0,
            left: value_f64(engine, object, "x").unwrap_or(0.0) as i32,
            right: 0,
        };
    }
    let mask = engine
        .get_property(object, "mask")
        .ok()
        .and_then(|value| value.as_object())
        .and_then(|region| {
            let rects = engine
                .get_property(region, "rects")
                .ok()
                .and_then(|value| match value {
                    QmlValue::Array(items) => Some(items),
                    _ => None,
                })
                .map(|items| {
                    items
                        .into_iter()
                        .filter_map(|item| match item {
                            QmlValue::Map(map) => {
                                let x = map.get("x").and_then(QmlValue::as_f64).unwrap_or(0.0) as i32;
                                let y = map.get("y").and_then(QmlValue::as_f64).unwrap_or(0.0) as i32;
                                let w = map
                                    .get("width")
                                    .or_else(|| map.get("w"))
                                    .and_then(QmlValue::as_f64)
                                    .unwrap_or(0.0) as i32;
                                let h = map
                                    .get("height")
                                    .or_else(|| map.get("h"))
                                    .and_then(QmlValue::as_f64)
                                    .unwrap_or(0.0) as i32;
                                Some((x, y, w, h))
                            }
                            _ => None,
                        })
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            if rects.is_empty() {
                None
            } else {
                Some(kani_shell::window::Region::from_rects(rects))
            }
        });
    let spec = WindowSpec {
        layer,
        namespace: namespace.clone(),
        anchors,
        size,
        margins,
        exclusive_zone,
        keyboard_interactivity: keyboard,
        output: output.clone(),
        scale: 1.0,
        xdg_role: matches!(kind, WindowKind::Floating),
        background: background.clone(),
        focusable,
        visible,
        mask,
    };
    let role = classify_role(engine, object, &namespace);
    let id_name = engine.object(object).and_then(|obj| obj.id_name.clone());
    Some(ManifestWindow {
        object,
        kind,
        type_name,
        role,
        id_name,
        spec,
    })
}

pub fn build_manifest(engine: &Engine) -> RuntimeManifest {
    let ids = engine.object_ids();
    let mut manifest = RuntimeManifest {
        windows: Vec::new(),
        object_count: ids.len(),
        type_counts: BTreeMap::new(),
    };
    for id in ids {
        if let Some(type_name) = engine.type_name(id) {
            *manifest
                .type_counts
                .entry(type_name.to_string())
                .or_insert(0) += 1;
            let kind = match type_name {
                "PanelWindow" => Some(WindowKind::Panel),
                "FloatingWindow" => Some(WindowKind::Floating),
                "PopupWindow" => Some(WindowKind::Popup),
                _ => None,
            };
            if let Some(kind) = kind {
                if let Some(entry) = build_window_entry(engine, id, kind) {
                    manifest.windows.push(entry);
                }
            }
        }
    }
    manifest
        .windows
        .sort_by(|a, b| (a.object.0).cmp(&b.object.0));
    manifest
}
