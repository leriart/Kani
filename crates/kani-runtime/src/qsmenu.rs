// SPDX-License-Identifier: AGPL-3.0-only
//! Real desktop-entry catalog and Quickshell menu model (`DesktopEntries`,
//! `DesktopEntry`, `DesktopAction`, `QsMenuHandle`, `QsMenuEntry`,
//! `QsMenuOpener`, `QsMenuAnchor`).

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use qml_runtime::{Engine, ObjectId, QmlValue};
use qml_syntax::PropertyKind;

use crate::state::SharedState;
use crate::types::{add_prop, mutate_type};

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct DesktopActionData {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub exec_string: String,
    pub command: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct DesktopEntryData {
    pub id: String,
    pub name: String,
    pub generic_name: String,
    pub comment: String,
    pub icon: String,
    pub exec_string: String,
    pub command: Vec<String>,
    pub working_directory: String,
    pub run_in_terminal: bool,
    pub categories: Vec<String>,
    pub keywords: Vec<String>,
    pub actions: Vec<DesktopActionData>,
    pub no_display: bool,
    pub hidden: bool,
    pub startup_class: String,
    pub file_path: String,
}

#[derive(Default)]
struct CatalogState {
    entries: Vec<DesktopEntryData>,
    by_id: HashMap<String, usize>,
    entry_objects: HashMap<String, ObjectId>,
    desktop_object: Option<ObjectId>,
    built: bool,
}

#[derive(Debug, Clone, Default)]
struct MenuBinding {
    command: Vec<String>,
    desktop_entry: Option<ObjectId>,
    desktop_action: Option<ObjectId>,
    children_model: Vec<ObjectId>,
    has_children: bool,
    display_window: Option<ObjectId>,
}

type MenuReg = Rc<RefCell<MenuState>>;

#[derive(Default)]
struct MenuState {
    catalog: CatalogState,
    entry_data: HashMap<ObjectId, DesktopEntryData>,
    action_data: HashMap<ObjectId, DesktopActionData>,
    menu_bindings: HashMap<ObjectId, MenuBinding>,
    opener_menus: HashMap<ObjectId, ObjectId>,
    anchor_menus: HashMap<ObjectId, ObjectId>,
    anchors_by_menu: HashMap<ObjectId, Vec<ObjectId>>,
    menu_children: HashMap<ObjectId, Vec<ObjectId>>,
    watched_menus: std::collections::HashSet<(ObjectId, ObjectId)>,
}

pub(crate) fn install_qsmenu_types(engine: &mut Engine) {
    mutate_type(engine, "DesktopEntries", |meta| {
        add_prop(meta, "applications", PropertyKind::Var, empty_model(), true);
        add_prop(meta, "all", PropertyKind::Var, empty_model(), true);
        ensure_signal(meta, "applicationsChanged");
        ensure_method(meta, "byId");
        ensure_method(meta, "heuristicLookup");
        ensure_method(meta, "reload");
        ensure_method(meta, "lookup");
        ensure_method(meta, "launch");
    });
    mutate_type(engine, "DesktopEntry", |meta| {
        for (name, kind, default, readonly) in [
            ("id", PropertyKind::String, s(""), false),
            ("name", PropertyKind::String, s(""), false),
            ("genericName", PropertyKind::String, s(""), false),
            ("comment", PropertyKind::String, s(""), false),
            ("icon", PropertyKind::String, s(""), false),
            ("exec", PropertyKind::String, s(""), false),
            ("execString", PropertyKind::String, s(""), false),
            ("command", PropertyKind::List, QmlValue::Array(Vec::new()), false),
            ("workingDirectory", PropertyKind::String, s(""), false),
            ("runInTerminal", PropertyKind::Bool, QmlValue::Bool(false), false),
            ("terminal", PropertyKind::Bool, QmlValue::Bool(false), false),
            ("categories", PropertyKind::List, QmlValue::Array(Vec::new()), false),
            ("keywords", PropertyKind::List, QmlValue::Array(Vec::new()), false),
            ("actions", PropertyKind::List, QmlValue::Array(Vec::new()), true),
            ("noDisplay", PropertyKind::Bool, QmlValue::Bool(false), false),
            ("hidden", PropertyKind::Bool, QmlValue::Bool(false), false),
            ("startupClass", PropertyKind::String, s(""), false),
            ("filePath", PropertyKind::String, s(""), false),
        ] {
            add_prop(meta, name, kind, default, readonly);
        }
        for sig in [
            "categoriesChanged", "commandChanged", "commentChanged",
            "execStringChanged", "genericNameChanged", "iconChanged",
            "keywordsChanged", "nameChanged", "noDisplayChanged",
            "runInTerminalChanged", "startupClassChanged",
            "workingDirectoryChanged",
        ] {
            ensure_signal(meta, sig);
        }
        ensure_method(meta, "execute");
    });
    mutate_type(engine, "DesktopAction", |meta| {
        for (name, kind, default, readonly) in [
            ("id", PropertyKind::String, s(""), false),
            ("name", PropertyKind::String, s(""), false),
            ("icon", PropertyKind::String, s(""), false),
            ("exec", PropertyKind::String, s(""), false),
            ("execString", PropertyKind::String, s(""), false),
            ("command", PropertyKind::List, QmlValue::Array(Vec::new()), false),
        ] {
            add_prop(meta, name, kind, default, readonly);
        }
        for sig in [
            "commandChanged", "execStringChanged", "iconChanged", "nameChanged",
        ] {
            ensure_signal(meta, sig);
        }
        ensure_method(meta, "execute");
    });

    for name in ["QsMenuHandle", "QsMenuEntry", "QsMenuOpener", "QsMenuAnchor"] {
        mutate_type(engine, name, |meta| {
            ensure_signal(meta, "menuChanged");
        });
    }
    mutate_type(engine, "QsMenuHandle", |meta| {
        add_prop(meta, "items", PropertyKind::Var, QmlValue::Array(Vec::new()), false);
        add_prop(meta, "model", PropertyKind::Var, QmlValue::Array(Vec::new()), false);
        add_prop(meta, "children", PropertyKind::Var, empty_model(), true);
    });
    mutate_type(engine, "QsMenuEntry", |meta| {
        meta.properties.retain(|prop| prop.name != "triggered");
        for (name, kind, default, readonly) in [
            ("text", PropertyKind::String, s(""), false),
            ("icon", PropertyKind::String, s(""), false),
            ("enabled", PropertyKind::Bool, QmlValue::Bool(true), false),
            ("visible", PropertyKind::Bool, QmlValue::Bool(true), false),
            ("isSeparator", PropertyKind::Bool, QmlValue::Bool(false), false),
            ("hasChildren", PropertyKind::Bool, QmlValue::Bool(false), false),
            ("buttonType", PropertyKind::Int, QmlValue::Number(0.0), false),
            ("checkState", PropertyKind::Int, QmlValue::Number(0.0), false),
            ("children", PropertyKind::Var, empty_model(), true),
        ] {
            add_prop(meta, name, kind, default, readonly);
        }
        for sig in [
            "buttonTypeChanged", "checkStateChanged", "closed", "enabledChanged",
            "hasChildrenChanged", "iconChanged", "isSeparatorChanged", "opened",
            "textChanged", "triggered",
        ] {
            ensure_signal(meta, sig);
        }
        ensure_method(meta, "display");
        ensure_method(meta, "trigger");
        ensure_method(meta, "activate");
        ensure_method(meta, "close");
    });
    mutate_type(engine, "QsMenuOpener", |meta| {
        add_prop(meta, "menu", PropertyKind::Var, QmlValue::Null, false);
        add_prop(meta, "children", PropertyKind::Var, empty_model(), true);
        add_prop(meta, "opened", PropertyKind::Bool, QmlValue::Bool(false), false);
        add_prop(meta, "menuHandle", PropertyKind::Var, QmlValue::Null, false);
        add_prop(meta, "anchorItem", PropertyKind::Var, QmlValue::Null, false);
        add_prop(meta, "currentMenu", PropertyKind::Var, QmlValue::Null, false);
        ensure_signal(meta, "childrenChanged");
        ensure_signal(meta, "menuChanged");
        for m in ["onMenuDestroyed", "open", "close", "openChild", "closeChild", "updateLayout"] {
            ensure_method(meta, m);
        }
    });
    mutate_type(engine, "QsMenuAnchor", |meta| {
        add_prop(meta, "anchor", PropertyKind::Var, QmlValue::Null, true);
        add_prop(meta, "menu", PropertyKind::Var, QmlValue::Null, false);
        add_prop(meta, "visible", PropertyKind::Bool, QmlValue::Bool(false), true);
        for sig in ["closed", "menuChanged", "opened", "visibleChanged"] {
            ensure_signal(meta, sig);
        }
        for m in ["close", "onMenuChanged", "onMenuDestroyed", "open"] {
            ensure_method(meta, m);
        }
    });
}

pub(crate) fn register_qsmenu_hooks(engine: &mut Engine, shared: SharedState) {
    let reg: MenuReg = Rc::new(RefCell::new(MenuState::default()));

    register_desktop_factories(engine, shared.clone(), reg.clone());
    register_menu_factories(engine, shared, reg.clone());

    // Rebuild the catalog eagerly from virtual files/env so bindings on
    // load see applications immediately.
    if let Some(QmlValue::Object(desktop)) = engine.global_value("DesktopEntries") {
        reg.borrow_mut().catalog.desktop_object = Some(desktop);
        rebuild_catalog(engine, reg.clone(), false);
    }

    let reg_destroy = reg.clone();
    engine.register_native_global_destroy_hook(move |_engine, object| {
        let mut state = reg_destroy.borrow_mut();
        state.entry_data.remove(&object);
        state.action_data.remove(&object);
        state.menu_bindings.remove(&object);
        state.opener_menus.remove(&object);
        if state.anchor_menus.remove(&object).is_some() {
            state.anchors_by_menu.remove(&object);
        }
        for anchors in state.anchors_by_menu.values_mut() {
            anchors.retain(|id| *id != object);
        }
        // Close anchors whose menu was destroyed.
        let affected: Vec<ObjectId> = state
            .anchors_by_menu
            .iter()
            .filter(|(_, v)| v.is_empty())
            .map(|(k, _)| *k)
            .collect();
        for menu in affected {
            state.anchors_by_menu.remove(&menu);
        }
        state.menu_children.remove(&object);
        state.watched_menus.retain(|(owner, menu)| *owner != object && *menu != object);
    });
}

fn register_desktop_factories(engine: &mut Engine, shared: SharedState, reg: MenuReg) {
    // DesktopEntry factory.
    {
        let reg_c = reg.clone();
        let shared_c = shared.clone();
        engine.register_native_factory("DesktopEntry", move |engine, object| {
            let reg_l = reg_c.clone();
            engine.register_native_property_listener(
                object,
                "execString",
                move |engine, object, _n, value| {
                    let exec = value.to_js_string();
                    let command = parse_exec_command(
                        &exec,
                        &string_prop(engine, object, "name"),
                        &string_prop(engine, object, "icon"),
                        &string_prop(engine, object, "filePath"),
                    );
                    let _ = set_if_changed(engine, object, "exec", QmlValue::String(exec));
                    let _ = set_if_changed(
                        engine,
                        object,
                        "command",
                        QmlValue::Array(command.into_iter().map(QmlValue::String).collect()),
                    );
                    let _ = reg_l;
                },
            );
            // Support legacy `exec` assignments too.
            engine.register_native_property_listener(object, "exec", |engine, object, _n, value| {
                let exec = value.to_js_string();
                if string_prop(engine, object, "execString") != exec {
                    let _ = set_if_changed(engine, object, "execString", QmlValue::String(exec));
                }
            });
            engine.register_native_method(object, "execute", {
                let shared = shared_c.clone();
                move |engine, object, _args| {
                    execute_desktop_object(engine, object, &shared);
                    Ok(QmlValue::Undefined)
                }
            });
        });
    }
    // DesktopAction factory.
    {
        let shared_c = shared.clone();
        engine.register_native_factory("DesktopAction", move |engine, object| {
            engine.register_native_property_listener(object, "execString", |engine, object, _n, value| {
                let exec = value.to_js_string();
                let command = parse_exec_command(
                    &exec,
                    &string_prop(engine, object, "name"),
                    &string_prop(engine, object, "icon"),
                    "",
                );
                let _ = set_if_changed(engine, object, "exec", QmlValue::String(exec));
                let _ = set_if_changed(
                    engine,
                    object,
                    "command",
                    QmlValue::Array(command.into_iter().map(QmlValue::String).collect()),
                );
            });
            engine.register_native_method(object, "execute", {
                let shared = shared_c.clone();
                move |engine, object, _args| {
                    execute_desktop_object(engine, object, &shared);
                    Ok(QmlValue::Undefined)
                }
            });
        });
    }
    // DesktopEntries singleton methods.
    if let Some(QmlValue::Object(desktop)) = engine.global_value("DesktopEntries") {
        {
            let reg = reg.clone();
            engine.register_native_method(desktop, "byId", move |engine, _object, args| {
                ensure_catalog(engine, &reg);
                let raw = args.first().map(QmlValue::to_js_string).unwrap_or_default();
                let entry = lookup_by_id(&reg.borrow().catalog, &raw);
                Ok(entry
                    .map(|idx| {
                        let state = reg.borrow();
                        state
                            .catalog
                            .entries
                            .get(idx)
                            .and_then(|entry| state.catalog.entry_objects.get(&entry.id).copied())
                            .map(QmlValue::Object)
                            .unwrap_or(QmlValue::Null)
                    })
                    .unwrap_or(QmlValue::Null))
            });
        }
        {
            let reg = reg.clone();
            engine.register_native_method(desktop, "heuristicLookup", move |engine, _object, args| {
                ensure_catalog(engine, &reg);
                let query = args.first().map(QmlValue::to_js_string).unwrap_or_default();
                let idx = heuristic_lookup(&reg.borrow().catalog, &query);
                Ok(idx
                    .and_then(|idx| {
                        let state = reg.borrow();
                        state
                            .catalog
                            .entries
                            .get(idx)
                            .and_then(|entry| state.catalog.entry_objects.get(&entry.id).copied())
                            .map(QmlValue::Object)
                    })
                    .unwrap_or(QmlValue::Null))
            });
        }
        {
            let reg = reg.clone();
            engine.register_native_method(desktop, "lookup", move |engine, _object, args| {
                ensure_catalog(engine, &reg);
                let raw = args.first().map(QmlValue::to_js_string).unwrap_or_default();
                let idx = lookup_by_id(&reg.borrow().catalog, &raw)
                    .or_else(|| heuristic_lookup(&reg.borrow().catalog, &raw));
                Ok(idx
                    .and_then(|idx| {
                        let state = reg.borrow();
                        state
                            .catalog
                            .entries
                            .get(idx)
                            .and_then(|entry| state.catalog.entry_objects.get(&entry.id).copied())
                            .map(QmlValue::Object)
                    })
                    .unwrap_or(QmlValue::Null))
            });
        }
        {
            let reg = reg.clone();
            engine.register_native_method(desktop, "reload", move |engine, _object, _args| {
                rebuild_catalog(engine, reg.clone(), true);
                Ok(QmlValue::Undefined)
            });
        }
        {
            let reg = reg.clone();
            let shared_c = shared.clone();
            engine.register_native_method(desktop, "launch", move |engine, _object, args| {
                ensure_catalog(engine, &reg);
                let raw = args.first().map(QmlValue::to_js_string).unwrap_or_default();
                let idx = lookup_by_id(&reg.borrow().catalog, &raw);
                let command = idx
                    .and_then(|idx| {
                        let state = reg.borrow();
                        state
                            .catalog
                            .entries
                            .get(idx)
                            .map(|entry| entry.command.clone())
                    })
                    .unwrap_or_default();
                if !command.is_empty() {
                    run_command(&shared_c, &command);
                }
                Ok(QmlValue::Bool(!command.is_empty()))
            });
        }
    }
}

fn register_menu_factories(engine: &mut Engine, shared: SharedState, reg: MenuReg) {
    // QsMenuHandle generic model changes.
    engine.register_native_factory("QsMenuHandle", |engine, object| {
        for prop in ["items", "model", "children"] {
            engine.register_native_property_listener(object, prop, |engine, object, _n, _v| {
                let _ = engine.emit_signal(object, "menuChanged", Vec::new());
            });
        }
    });

    // QsMenuEntry.
    {
        let reg_c = reg.clone();
        let shared_c = shared.clone();
        engine.register_native_factory("QsMenuEntry", move |engine, object| {
            let reg_l = reg_c.clone();
            let shared_l = shared_c.clone();
            engine.register_native_method(object, "trigger", move |engine, object, _args| {
                trigger_menu_entry(engine, object, &shared_l, &reg_l);
                Ok(QmlValue::Undefined)
            });
            let reg_l = reg_c.clone();
            let shared_l = shared_c.clone();
            engine.register_native_method(object, "activate", move |engine, object, _args| {
                trigger_menu_entry(engine, object, &shared_l, &reg_l);
                Ok(QmlValue::Undefined)
            });
            engine.register_native_method(object, "display", |engine, object, args| {
                display_menu_entry(engine, object, args);
                Ok(QmlValue::Undefined)
            });
            let reg_close = reg_c.clone();
            engine.register_native_method(object, "close", move |engine, object, _args| {
                let window = engine
                    .get_property(object, "__displayWindow")
                    .ok()
                    .and_then(|v| v.as_object())
                    .or_else(|| {
                        reg_close
                            .borrow()
                            .menu_bindings
                            .get(&object)
                            .and_then(|b| b.display_window)
                    });
                if let Some(window) = window {
                    if engine.object(window).is_some() {
                        let _ = engine.destroy_object(window);
                    }
                }
                let _ = engine.set_property(object, "__displayWindow", QmlValue::Null);
                let _ = engine.emit_signal(entity_parent_menu(engine, object).unwrap_or(object), "closed", Vec::new());
                let _ = engine.emit_signal(object, "closed", Vec::new());
                Ok(QmlValue::Undefined)
            });
        });
    }

    // QsMenuOpener.
    {
        let reg_c = reg.clone();
        engine.register_native_factory("QsMenuOpener", move |engine, object| {
            let reg_p = reg_c.clone();
            engine.register_native_property_listener(object, "menu", move |engine, object, _n, value| {
                rebuild_opener_children(engine, object, value, &reg_p);
            });
            let reg_u = reg_c.clone();
            engine.register_native_method(object, "updateLayout", move |engine, object, _args| {
                let menu = engine.get_property(object, "menu").unwrap_or(QmlValue::Null);
                rebuild_opener_children(engine, object, &menu, &reg_u);
                Ok(QmlValue::Undefined)
            });
            for (method, opened) in [("open", true), ("close", false)] {
                engine.register_native_method(object, method, move |engine, object, _args| {
                    let _ = set_if_changed(engine, object, "opened", QmlValue::Bool(opened));
                    Ok(QmlValue::Undefined)
                });
            }
            for m in ["openChild", "closeChild"] {
                engine.register_native_method(object, m, |engine, object, _args| {
                    let _ = engine.emit_signal(object, "childrenChanged", Vec::new());
                    Ok(QmlValue::Undefined)
                });
            }
            engine.register_native_method(object, "onMenuDestroyed", |engine, object, _args| {
                let _ = set_if_changed(engine, object, "menu", QmlValue::Null);
                let _ = set_if_changed(engine, object, "children", empty_model());
                Ok(QmlValue::Undefined)
            });
        });
    }

    // QsMenuAnchor.
    {
        let reg_c = reg.clone();
        engine.register_native_factory("QsMenuAnchor", move |engine, object| {
            let anchor = engine.create_object("PopupAnchor", Some(object));
            let _ = engine.set_property(object, "anchor", QmlValue::Object(anchor));
            let _ = engine.set_property(object, "visible", QmlValue::Bool(false));
            let reg_p = reg_c.clone();
            engine.register_native_property_listener(object, "menu", move |engine, object, _n, value| {
                update_anchor_menu(engine, object, value, &reg_p);
            });
            engine.register_native_method(object, "open", {
                let reg_o = reg_c.clone();
                move |engine, object, _args| {
                    let visible = bool_prop(engine, object, "visible");
                    if !visible {
                        let _ = engine.set_property(object, "visible", QmlValue::Bool(true));
                        let _ = engine.emit_signal(object, "opened", Vec::new());
                    }
                    // Build the menu tree if not yet built.
                    let menu = engine.get_property(object, "menu").unwrap_or(QmlValue::Null);
                    update_anchor_menu(engine, object, &menu, &reg_o);
                    Ok(QmlValue::Undefined)
                }
            });
            engine.register_native_method(object, "close", {
                let reg_c = reg_c.clone();
                move |engine, object, _args| {
                    let visible = bool_prop(engine, object, "visible");
                    if visible {
                        let _ = engine.set_property(object, "visible", QmlValue::Bool(false));
                        let _ = engine.emit_signal(object, "closed", Vec::new());
                    }
                    let _ = reg_c;
                    Ok(QmlValue::Undefined)
                }
            });
            for m in ["onMenuChanged", "onMenuDestroyed"] {
                engine.register_native_method(object, m, |engine, object, _args| {
                    let _ = engine.set_property(object, "visible", QmlValue::Bool(false));
                    Ok(QmlValue::Undefined)
                });
            }
        });
    }
}

// ---------------------------------------------------------------------------
// Desktop catalog
// ---------------------------------------------------------------------------

fn rebuild_catalog(engine: &mut Engine, reg: MenuReg, emit_changed: bool) {
    let desktop = reg
        .borrow()
        .catalog
        .desktop_object
        .or_else(|| engine.global_value("DesktopEntries").and_then(|v| v.as_object()));
    let Some(desktop) = desktop else {
        return;
    };
    let entries = load_desktop_entries(engine);
    let mut by_id = HashMap::new();
    for (index, entry) in entries.iter().enumerate() {
        by_id.insert(entry.id.to_ascii_lowercase(), index);
        by_id.entry(entry.id.to_ascii_lowercase() + ".desktop").or_insert(index);
    }
    // Reuse entry objects where possible.
    let mut existing_objects: HashMap<String, ObjectId> = reg
        .borrow_mut()
        .catalog
        .entry_objects
        .clone();
    let mut new_objects = HashMap::new();
    let mut application_values = Vec::new();
    let mut all_values = Vec::new();
    for entry in &entries {
        let object = existing_objects
            .remove(&entry.id)
            .filter(|id| engine.object(*id).is_some())
            .unwrap_or_else(|| engine.create_object("DesktopEntry", Some(desktop)));
        apply_desktop_entry(engine, object, entry);
        new_objects.insert(entry.id.clone(), object);
        all_values.push(QmlValue::Object(object));
        if !entry.hidden && !entry.no_display {
            application_values.push(QmlValue::Object(object));
        }
        reg.borrow_mut().entry_data.insert(object, entry.clone());
    }
    // Destroy stale entry objects we previously created.
    for (_, stale) in existing_objects {
        if engine.object(stale).is_some() {
            engine.destroy_object(stale);
        }
    }
    {
        let mut state = reg.borrow_mut();
        state.catalog.entries = entries;
        state.catalog.by_id = by_id;
        state.catalog.entry_objects = new_objects;
        state.catalog.built = true;
        state.catalog.desktop_object = Some(desktop);
    }
    let applications = model_from(application_values);
    let all = model_from(all_values);
    let changed = set_if_changed(engine, desktop, "applications", applications);
    let _ = set_if_changed(engine, desktop, "all", all);
    if emit_changed && !changed {
        let _ = engine.emit_signal(desktop, "applicationsChanged", Vec::new());
    }
}

fn ensure_catalog(engine: &mut Engine, reg: &MenuReg) {
    let built = reg.borrow().catalog.built;
    if !built {
        rebuild_catalog(engine, reg.clone(), false);
    }
}

fn apply_desktop_entry(engine: &mut Engine, object: ObjectId, entry: &DesktopEntryData) {
    let _ = set_if_changed(engine, object, "id", QmlValue::String(entry.id.clone()));
    let _ = set_if_changed(engine, object, "name", QmlValue::String(entry.name.clone()));
    let _ = set_if_changed(engine, object, "genericName", QmlValue::String(entry.generic_name.clone()));
    let _ = set_if_changed(engine, object, "comment", QmlValue::String(entry.comment.clone()));
    let _ = set_if_changed(engine, object, "icon", QmlValue::String(entry.icon.clone()));
    let _ = set_if_changed(engine, object, "execString", QmlValue::String(entry.exec_string.clone()));
    let _ = set_if_changed(engine, object, "exec", QmlValue::String(entry.exec_string.clone()));
    let _ = set_if_changed(
        engine,
        object,
        "command",
        QmlValue::Array(entry.command.iter().cloned().map(QmlValue::String).collect()),
    );
    let _ = set_if_changed(engine, object, "workingDirectory", QmlValue::String(entry.working_directory.clone()));
    let _ = set_if_changed(engine, object, "runInTerminal", QmlValue::Bool(entry.run_in_terminal));
    let _ = set_if_changed(engine, object, "terminal", QmlValue::Bool(entry.run_in_terminal));
    let _ = set_if_changed(
        engine,
        object,
        "categories",
        QmlValue::Array(entry.categories.iter().cloned().map(QmlValue::String).collect()),
    );
    let _ = set_if_changed(
        engine,
        object,
        "keywords",
        QmlValue::Array(entry.keywords.iter().cloned().map(QmlValue::String).collect()),
    );
    let _ = set_if_changed(engine, object, "noDisplay", QmlValue::Bool(entry.no_display));
    let _ = set_if_changed(engine, object, "hidden", QmlValue::Bool(entry.hidden));
    let _ = set_if_changed(engine, object, "startupClass", QmlValue::String(entry.startup_class.clone()));
    let _ = set_if_changed(engine, object, "filePath", QmlValue::String(entry.file_path.clone()));

    // Actions.
    let old_actions = engine
        .get_property(object, "actions")
        .ok()
        .and_then(|v| v.as_array().map(|a| a.to_vec()))
        .unwrap_or_default();
    let mut action_ids = Vec::new();
    for (index, action) in entry.actions.iter().enumerate() {
        let action_obj = old_actions
            .get(index)
            .and_then(QmlValue::as_object)
            .filter(|id| engine.object(*id).is_some())
            .unwrap_or_else(|| engine.create_object("DesktopAction", Some(object)));
        let _ = set_if_changed(engine, action_obj, "id", QmlValue::String(action.id.clone()));
        let _ = set_if_changed(engine, action_obj, "name", QmlValue::String(action.name.clone()));
        let _ = set_if_changed(engine, action_obj, "icon", QmlValue::String(action.icon.clone()));
        let _ = set_if_changed(engine, action_obj, "execString", QmlValue::String(action.exec_string.clone()));
        let _ = set_if_changed(engine, action_obj, "exec", QmlValue::String(action.exec_string.clone()));
        let _ = set_if_changed(
            engine,
            action_obj,
            "command",
            QmlValue::Array(action.command.iter().cloned().map(QmlValue::String).collect()),
        );
        action_ids.push(QmlValue::Object(action_obj));
    }
    for stale in old_actions.iter().skip(entry.actions.len()) {
        if let Some(id) = stale.as_object() {
            if engine.object(id).is_some() {
                engine.destroy_object(id);
            }
        }
    }
    let _ = set_if_changed(engine, object, "actions", QmlValue::Array(action_ids));
}

fn load_desktop_entries(engine: &Engine) -> Vec<DesktopEntryData> {
    let mut sources: Vec<(String, String, String)> = Vec::new(); // (id, content, path)
    // Virtual files are always injectable and deterministic.
    {
        // Virtual files live on RuntimeState; we can read them through the
        // shared state only inside hooks, but desktop loading is also called
        // from the shared-aware wrapper below via engine property fallback.
        // The engine does not expose the runtime files map directly, so the
        // hook installs a virtual-file bridge as engine properties.
    }
    // Engine-installed bridge properties: __kani_desktop_dirs and
    // __kani_desktop_virtual.
    if let Ok(QmlValue::Map(virtuals)) = engine.get_property(engine_bridge_dummy(engine), "__kani_desktop_virtual") {
        for (path, content) in virtuals {
            if let Some(id) = desktop_id_from_path(Path::new(&path)) {
                sources.push((id, content.to_js_string(), path));
            }
        }
    }
    let dirs = desktop_search_dirs(engine);
    for dir in dirs {
        collect_desktop_files(&dir, &mut sources, 0);
    }
    // First source wins (XDG precedence), dedupe by id.
    let mut seen = HashMap::new();
    let mut entries = Vec::new();
    for (id, content, path) in sources {
        let key = id.to_ascii_lowercase();
        if seen.contains_key(&key) {
            continue;
        }
        seen.insert(key.clone(), ());
        let mut data = parse_desktop_entry(&content, &id, &path);
        if data.name.is_empty() {
            data.name = id.clone();
        }
        entries.push(data);
    }
    entries.sort_by(|a, b| a.id.to_ascii_lowercase().cmp(&b.id.to_ascii_lowercase()));
    entries
}

fn desktop_search_dirs(engine: &Engine) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    let mut push = |path: String| {
        let trimmed = path.trim().trim_end_matches('/').to_string();
        if trimmed.is_empty() {
            return;
        }
        let path = PathBuf::from(trimmed);
        if !dirs.contains(&path) {
            dirs.push(path);
        }
    };
    let env = |name: &str| -> Option<String> {
        engine
            .get_property(engine_bridge_dummy(engine), &format!("__kani_env_{name}"))
            .ok()
            .map(|v| v.to_js_string())
            .filter(|v| !v.is_empty())
    };
    // Explicit desktop vars first.
    for var in ["KANI_DESKTOP_DIRS", "KANI_DESKTOP_DIR"] {
        if let Some(value) = env(var) {
            for part in value.split(':') {
                push(part.to_string());
            }
        }
    }
    if let Some(data_home) = env("XDG_DATA_HOME") {
        push(format!("{data_home}/applications"));
        push(data_home.clone());
    } else if let Some(home) = env("HOME") {
        push(format!("{home}/.local/share/applications"));
    }
    if let Some(data_dirs) = env("XDG_DATA_DIRS") {
        for part in data_dirs.split(':') {
            if !part.trim().is_empty() {
                push(format!("{part}/applications"));
            }
        }
    } else {
        push("/usr/local/share/applications".into());
        push("/usr/share/applications".into());
    }
    // Also accept directories explicitly listed in the bridge; if a path
    // itself ends in `applications`, scan as-is.
    dirs.retain(|dir| dir.exists());
    dirs
}

fn collect_desktop_files(dir: &Path, out: &mut Vec<(String, String, String)>, depth: u32) {
    if depth > 4 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .collect();
    paths.sort();
    for path in paths {
        if path.is_dir() {
            collect_desktop_files(&path, out, depth + 1);
        } else if path.extension().and_then(|e| e.to_str()) == Some("desktop") {
            if let Ok(content) = std::fs::read_to_string(&path) {
                let relative = path.strip_prefix(dir).unwrap_or(&path);
                let id = desktop_id_from_relative(relative);
                out.push((id, content, path.to_string_lossy().into_owned()));
            }
        }
    }
}

fn desktop_id_from_path(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_str()?;
    if !name.ends_with(".desktop") {
        return None;
    }
    Some(name.trim_end_matches(".desktop").to_string())
}

fn desktop_id_from_relative(path: &Path) -> String {
    let mut parts: Vec<String> = Vec::new();
    for component in path.components() {
        parts.push(component.as_os_str().to_string_lossy().into_owned());
    }
    let joined = parts.join("-");
    joined.trim_end_matches(".desktop").to_string()
}

// The engine bridge object keeps access to runtime env/virtual files without
// threading SharedState through every helper; hooks install its properties.
fn engine_bridge_dummy(engine: &Engine) -> ObjectId {
    engine
        .global_value("__kani_desktop_bridge")
        .and_then(|v| v.as_object())
        .unwrap_or(ObjectId(0))
}

pub(crate) fn install_desktop_bridge(engine: &mut Engine, shared: &SharedState) {
    let bridge = engine.create_object("QtObject", None);
    for var in [
        "XDG_DATA_HOME", "XDG_DATA_DIRS", "HOME", "KANI_DESKTOP_DIRS",
        "KANI_DESKTOP_DIR", "LANG", "LC_ALL",
    ] {
        let value = shared.borrow().env(var).unwrap_or_default();
        let _ = engine.set_property(bridge, &format!("__kani_env_{var}"), QmlValue::String(value));
    }
    let mut virtuals = BTreeMap::new();
    for (path, bytes) in &shared.borrow().files {
        if path.ends_with(".desktop") {
            virtuals.insert(
                path.clone(),
                QmlValue::String(String::from_utf8_lossy(bytes).into_owned()),
            );
        }
    }
    let _ = engine.set_property(bridge, "__kani_desktop_virtual", QmlValue::Map(virtuals));
    engine.install_global_value("__kani_desktop_bridge", QmlValue::Object(bridge));
}

pub(crate) fn parse_desktop_entry(content: &str, id: &str, file_path: &str) -> DesktopEntryData {
    let mut data = DesktopEntryData {
        id: id.to_string(),
        file_path: file_path.to_string(),
        ..Default::default()
    };
    let mut in_entry = false;
    let mut current_action: Option<usize> = None;
    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            let section = &line[1..line.len() - 1];
            in_entry = section == "Desktop Entry";
            current_action = section
                .strip_prefix("Desktop Action ")
                .map(|action_id| {
                    if let Some(index) = data.actions.iter().position(|a| a.id == action_id) {
                        index
                    } else {
                        let index = data.actions.len();
                        data.actions.push(DesktopActionData {
                            id: action_id.to_string(),
                            name: action_id.to_string(),
                            ..Default::default()
                        });
                        index
                    }
                });
            continue;
        }
        let Some((raw_key, raw_value)) = line.split_once('=') else {
            continue;
        };
        let key = raw_key.trim().split('[').next().unwrap_or("").trim();
        let localized = raw_key.trim().contains('[');
        if localized {
            continue;
        }
        let value = raw_value.trim().to_string();
        if in_entry {
            match key {
                "Name" => data.name = unescape_desktop(&value),
                "GenericName" => data.generic_name = unescape_desktop(&value),
                "Comment" => data.comment = unescape_desktop(&value),
                "Icon" => data.icon = value,
                "Exec" => data.exec_string = value,
                "Path" => data.working_directory = value,
                "Terminal" => data.run_in_terminal = parse_bool(&value),
                "NoDisplay" => data.no_display = parse_bool(&value),
                "Hidden" => data.hidden = parse_bool(&value),
                "StartupWMClass" => data.startup_class = value,
                "Categories" => data.categories = split_list(&value),
                "Keywords" => data.keywords = split_list(&value),
                "Actions" => {
                    for action_id in split_list(&value) {
                        if !data.actions.iter().any(|a| a.id == action_id) {
                            data.actions.push(DesktopActionData {
                                id: action_id.clone(),
                                name: action_id,
                                ..Default::default()
                            });
                        }
                    }
                }
                _ => {}
            }
        } else if let Some(index) = current_action {
            if let Some(action) = data.actions.get_mut(index) {
                match key {
                    "Name" => action.name = unescape_desktop(&value),
                    "Icon" => action.icon = value,
                    "Exec" => action.exec_string = value,
                    _ => {}
                }
            }
        }
    }
    data.command = parse_exec_command(&data.exec_string, &data.name, &data.icon, file_path);
    for action in &mut data.actions {
        action.command = parse_exec_command(&action.exec_string, &data.name, &data.icon, file_path);
    }
    data
}

fn unescape_desktop(value: &str) -> String {
    value
        .replace("\\s", " ")
        .replace("\\n", "\n")
        .replace("\\t", "\t")
        .replace("\\r", "\r")
        .replace("\\\\", "\\")
}

fn split_list(value: &str) -> Vec<String> {
    value
        .split(';')
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(str::to_string)
        .collect()
}

fn parse_bool(value: &str) -> bool {
    matches!(value.trim().to_ascii_lowercase().as_str(), "true" | "1" | "yes")
}

pub(crate) fn parse_exec_command(
    exec: &str,
    name: &str,
    icon: &str,
    desktop_path: &str,
) -> Vec<String> {
    let mut tokens: Vec<String> = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for ch in exec.chars() {
        if escaped {
            current.push(ch);
            escaped = false;
            continue;
        }
        match ch {
            '\\' if quote != Some('\'') => escaped = true,
            c if quote == Some(c) => quote = None,
            '"' | '\'' if quote.is_none() => quote = Some(ch),
            c if c.is_whitespace() && quote.is_none() => {
                if !current.is_empty() {
                    tokens.push(std::mem::take(&mut current));
                }
            }
            c => current.push(c),
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    let mut out = Vec::new();
    let mut icon_expanded = false;
    for token in tokens {
        match token.as_str() {
            "%f" | "%F" | "%u" | "%U" | "%d" | "%D" | "%n" | "%N" | "%v" | "%m" => continue,
            "%i" => {
                if !icon.is_empty() && !icon_expanded {
                    out.push("--icon".to_string());
                    out.push(icon.to_string());
                    icon_expanded = true;
                }
                continue;
            }
            "%c" => {
                if !name.is_empty() {
                    out.push(name.to_string());
                }
                continue;
            }
            "%k" => {
                if !desktop_path.is_empty() {
                    out.push(desktop_path.to_string());
                }
                continue;
            }
            "%%" => {
                out.push("%".to_string());
                continue;
            }
            _ => {}
        }
        // Embedded field codes in an argument.
        let cleaned = token
            .replace("%%", "%")
            .replace("%f", "")
            .replace("%F", "")
            .replace("%u", "")
            .replace("%U", "")
            .replace("%i", "")
            .replace("%c", name)
            .replace("%k", desktop_path)
            .replace("%d", "")
            .replace("%D", "")
            .replace("%n", "")
            .replace("%N", "")
            .replace("%v", "")
            .replace("%m", "");
        if !cleaned.is_empty() {
            out.push(cleaned);
        }
    }
    out
}

fn lookup_by_id(catalog: &CatalogState, raw: &str) -> Option<usize> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    let base = lower.trim_end_matches(".desktop").to_string();
    catalog
        .by_id
        .get(&lower)
        .copied()
        .or_else(|| catalog.by_id.get(&format!("{base}.desktop")).copied())
        .or_else(|| catalog.by_id.get(&base).copied())
}

fn normalize_match(value: &str) -> String {
    value
        .to_ascii_lowercase()
        .trim_end_matches(".desktop")
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .collect()
}

fn heuristic_lookup(catalog: &CatalogState, query: &str) -> Option<usize> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(index) = lookup_by_id(catalog, trimmed) {
        return Some(index);
    }
    let needle = normalize_match(trimmed);
    if needle.is_empty() {
        return None;
    }
    let lower_query = trimmed.to_ascii_lowercase();
    let mut best: Option<(i32, usize)> = None;
    for (index, entry) in catalog.entries.iter().enumerate() {
        let candidates = [
            entry.id.clone(),
            entry.name.clone(),
            entry.generic_name.clone(),
            entry.startup_class.clone(),
            entry.icon.clone(),
        ];
        let mut score = 0i32;
        for candidate in candidates.iter().filter(|c| !c.is_empty()) {
            let cand = normalize_match(candidate);
            if cand.is_empty() {
                continue;
            }
            if cand == needle {
                score = score.max(100);
            } else if cand.starts_with(&needle) || needle.starts_with(&cand) {
                score = score.max(70);
            } else if cand.contains(&needle) || needle.contains(&cand) {
                score = score.max(50);
            }
        }
        for keyword in &entry.keywords {
            let cand = normalize_match(keyword);
            if cand == needle || (!cand.is_empty() && cand.contains(&needle)) {
                score = score.max(60);
            }
        }
        if let Some(exec) = entry.command.first() {
            let base = Path::new(exec)
                .file_name()
                .and_then(|name| name.to_str())
                .map(normalize_match)
                .unwrap_or_default();
            if base == needle {
                score = score.max(80);
            }
        }
        if score > 0 && lower_query.contains(&entry.id.to_ascii_lowercase()) {
            score += 5;
        }
        if let Some((best_score, _)) = best {
            if score > best_score {
                best = Some((score, index));
            }
        } else if score > 0 {
            best = Some((score, index));
        }
    }
    best.map(|(_, index)| index)
}

fn execute_desktop_object(engine: &mut Engine, object: ObjectId, shared: &SharedState) {
    let command: Vec<String> = match engine.get_property(object, "command") {
        Ok(QmlValue::Array(items)) => items.iter().map(QmlValue::to_js_string).collect(),
        _ => {
            let exec = string_prop(engine, object, "execString");
            parse_exec_command(
                &exec,
                &string_prop(engine, object, "name"),
                &string_prop(engine, object, "icon"),
                &string_prop(engine, object, "filePath"),
            )
        }
    };
    let command: Vec<String> = command.into_iter().filter(|part| !part.is_empty()).collect();
    if command.is_empty() {
        return;
    }
    let run_terminal = bool_prop(engine, object, "runInTerminal")
        || bool_prop(engine, object, "terminal");
    let command = if run_terminal {
        let mut wrapped = vec!["x-terminal-emulator".to_string(), "-e".to_string()];
        wrapped.extend(command);
        wrapped
    } else {
        command
    };
    run_command(shared, &command);
}

fn run_command(shared: &SharedState, command: &[String]) {
    if command.is_empty() {
        return;
    }
    let real = {
        let mut state = shared.borrow_mut();
        state.exec_log.push(command.to_vec());
        state.config.allow_real_processes
    };
    if real {
        let _ = crate::io::spawn_detached_command(command);
    }
}

// ---------------------------------------------------------------------------
// Menu model
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Default)]
struct MenuNode {
    text: String,
    icon: String,
    enabled: bool,
    separator: bool,
    button_type: i64,
    check_state: i64,
    command: Vec<String>,
    desktop_entry: Option<ObjectId>,
    desktop_action: Option<ObjectId>,
    children: Vec<MenuNode>,
}

fn menu_nodes_from_value(engine: &Engine, value: &QmlValue, depth: usize) -> Vec<MenuNode> {
    if depth > 8 {
        return Vec::new();
    }
    match value {
        QmlValue::Array(items) => items
            .iter()
            .map(|item| menu_node_from_value(engine, item, depth))
            .filter(|node| !node.text.is_empty() || node.separator)
            .collect(),
        QmlValue::Map(map) => {
            if let Some(values) = map
                .get("values")
                .or_else(|| map.get("items"))
                .and_then(|v| v.as_array())
            {
                return menu_nodes_from_value(engine, &QmlValue::Array(values.to_vec()), depth);
            }
            vec![menu_node_from_value(engine, value, depth)]
        }
        QmlValue::Object(id) => menu_nodes_from_object(engine, *id, depth),
        _ => Vec::new(),
    }
}

fn menu_node_from_value(engine: &Engine, value: &QmlValue, depth: usize) -> MenuNode {
    match value {
        QmlValue::Map(map) => {
            let get_string = |keys: &[&str]| -> String {
                for key in keys {
                    if let Some(v) = map.get(*key) {
                        let text = v.to_js_string();
                        if !text.is_empty() {
                            return text;
                        }
                    }
                }
                String::new()
            };
            let text = get_string(&["text", "label", "name", "title"]);
            let icon = get_string(&["icon", "iconName"]);
            let separator = map
                .get("separator")
                .or_else(|| map.get("isSeparator"))
                .map(QmlValue::is_truthy)
                .unwrap_or(false)
                || map.get("type").is_some_and(|v| v.to_js_string() == "separator");
            let enabled = map.get("enabled").map(QmlValue::is_truthy).unwrap_or(true);
            let checkable = map.get("checkable").map(QmlValue::is_truthy).unwrap_or(false);
            let checked = map.get("checked").map(QmlValue::is_truthy).unwrap_or(false);
            let mut button_type = map
                .get("buttonType")
                .and_then(QmlValue::as_f64)
                .unwrap_or(if checkable { 1.0 } else { 0.0 }) as i64;
            let mut check_state = map
                .get("checkState")
                .and_then(QmlValue::as_f64)
                .unwrap_or(if checked { 1.0 } else { 0.0 }) as i64;
            if button_type == 0 && checkable {
                button_type = 1;
            }
            if check_state == 0 && checked {
                check_state = 1;
            }
            let command = map
                .get("command")
                .map(|v| match v {
                    QmlValue::Array(items) => items.iter().map(QmlValue::to_js_string).collect(),
                    QmlValue::String(text) => parse_exec_command(text, &text, &icon, ""),
                    _ => Vec::new(),
                })
                .or_else(|| {
                    map.get("exec")
                        .or_else(|| map.get("execString"))
                        .map(|v| parse_exec_command(&v.to_js_string(), &text, &icon, ""))
                })
                .unwrap_or_default();
            let mut node = MenuNode {
                text,
                icon,
                enabled,
                separator,
                button_type,
                check_state,
                command,
                ..Default::default()
            };
            if let Some(children) = map.get("children").or_else(|| map.get("items")) {
                node.children = menu_nodes_from_value(engine, children, depth + 1);
            }
            node
        }
        QmlValue::Object(id) => {
            menu_nodes_from_object(engine, *id, depth)
                .into_iter()
                .next()
                .unwrap_or_default()
        }
        QmlValue::String(text) if !text.is_empty() => MenuNode {
            text: text.clone(),
            enabled: true,
            ..Default::default()
        },
        _ => MenuNode::default(),
    }
}

fn menu_nodes_from_object(engine: &Engine, id: ObjectId, depth: usize) -> Vec<MenuNode> {
    if depth > 8 || engine.object(id).is_none() {
        return Vec::new();
    }
    let type_name = engine.type_name(id).unwrap_or("");
    if type_name == "DesktopAction" || type_name == "DesktopEntry" {
        return menu_nodes_from_desktop(engine, id, depth);
    }
    if type_name == "DesktopEntries" {
        let mut nodes = Vec::new();
        if let Ok(QmlValue::Map(map)) = engine.get_property(id, "applications") {
            if let Some(values) = map.get("values").and_then(|v| v.as_array()) {
                for value in values {
                    if let Some(entry) = value.as_object() {
                        nodes.push(MenuNode {
                            text: string_prop(engine, entry, "name"),
                            icon: string_prop(engine, entry, "icon"),
                            enabled: true,
                            desktop_entry: Some(entry),
                            ..Default::default()
                        });
                    }
                }
            }
        }
        return nodes;
    }
    if type_name == "DBusMenuItem" {
        let children = engine
            .get_property(id, "children")
            .ok()
            .map(|v| menu_nodes_from_value(engine, &v, depth + 1))
            .unwrap_or_default();
        return vec![MenuNode {
            text: {
                let text = string_prop(engine, id, "text");
                if text.is_empty() { string_prop(engine, id, "label") } else { text }
            },
            icon: string_prop(engine, id, "icon"),
            enabled: !engine
                .get_property(id, "enabled")
                .ok()
                .is_some_and(|v| !v.is_truthy()),
            separator: bool_prop(engine, id, "separator"),
            button_type: if bool_prop(engine, id, "checkable") { 1 } else { 0 },
            check_state: if bool_prop(engine, id, "checked") { 1 } else { 0 },
            children,
            ..Default::default()
        }];
    }
    if type_name == "QsMenuEntry" {
        // Existing entry object used as a submenu handle.
        let children = engine
            .get_property(id, "children")
            .ok()
            .map(|v| menu_nodes_from_value(engine, &v, depth + 1))
            .unwrap_or_default();
        return vec![MenuNode {
            text: string_prop(engine, id, "text"),
            icon: string_prop(engine, id, "icon"),
            enabled: bool_prop(engine, id, "enabled"),
            separator: bool_prop(engine, id, "isSeparator"),
            button_type: get_f64(engine, id, "buttonType").unwrap_or(0.0) as i64,
            check_state: get_f64(engine, id, "checkState").unwrap_or(0.0) as i64,
            children,
            ..Default::default()
        }];
    }
    // Generic handle: inspect items/model/children.
    for prop in ["items", "model", "children", "menu"] {
        if let Ok(value) = engine.get_property(id, prop) {
            let nodes = match &value {
                QmlValue::Array(_) => menu_nodes_from_value(engine, &value, depth + 1),
                QmlValue::Map(map) if map.contains_key("values") || map.contains_key("items") => {
                    menu_nodes_from_value(engine, &value, depth + 1)
                }
                QmlValue::Object(child) if *child != id => menu_nodes_from_value(engine, &value, depth + 1),
                _ => Vec::new(),
            };
            if !nodes.is_empty() {
                return nodes;
            }
        }
    }
    // Desktop entry/action-like object with actions property.
    if let Ok(QmlValue::Array(actions)) = engine.get_property(id, "actions") {
        if !actions.is_empty() {
            return menu_nodes_from_value(engine, &QmlValue::Array(actions), depth + 1);
        }
    }
    Vec::new()
}

fn menu_nodes_from_desktop(engine: &Engine, id: ObjectId, depth: usize) -> Vec<MenuNode> {
    let type_name = engine.type_name(id).unwrap_or("");
    if type_name == "DesktopAction" {
        let command = match engine.get_property(id, "command") {
            Ok(QmlValue::Array(items)) => items.iter().map(QmlValue::to_js_string).collect(),
            _ => parse_exec_command(
                &string_prop(engine, id, "execString"),
                &string_prop(engine, id, "name"),
                &string_prop(engine, id, "icon"),
                "",
            ),
        };
        return vec![MenuNode {
            text: string_prop(engine, id, "name"),
            icon: string_prop(engine, id, "icon"),
            enabled: true,
            command,
            desktop_action: Some(id),
            ..Default::default()
        }];
    }
    let actions = engine
        .get_property(id, "actions")
        .ok()
        .and_then(|v| v.as_array().map(|a| a.to_vec()))
        .unwrap_or_default();
    let mut nodes = Vec::new();
    for action in actions {
        if let Some(action_obj) = action.as_object() {
            let mut sub = menu_nodes_from_desktop(engine, action_obj, depth + 1);
            nodes.append(&mut sub);
        }
    }
    if nodes.is_empty() {
        let command = match engine.get_property(id, "command") {
            Ok(QmlValue::Array(items)) => items.iter().map(QmlValue::to_js_string).collect(),
            _ => parse_exec_command(
                &string_prop(engine, id, "execString"),
                &string_prop(engine, id, "name"),
                &string_prop(engine, id, "icon"),
                &string_prop(engine, id, "filePath"),
            ),
        };
        nodes.push(MenuNode {
            text: string_prop(engine, id, "name"),
            icon: string_prop(engine, id, "icon"),
            enabled: true,
            command,
            desktop_entry: Some(id),
            ..Default::default()
        });
    }
    nodes
}

fn build_menu_entries(
    engine: &mut Engine,
    parent: ObjectId,
    nodes: &[MenuNode],
    reg: &MenuReg,
) -> Vec<ObjectId> {
    let mut ids = Vec::new();
    for node in nodes {
        let entry = engine.create_object("QsMenuEntry", Some(parent));
        let _ = set_if_changed(engine, entry, "text", QmlValue::String(node.text.clone()));
        let _ = set_if_changed(engine, entry, "icon", QmlValue::String(node.icon.clone()));
        let _ = set_if_changed(engine, entry, "enabled", QmlValue::Bool(node.enabled));
        let _ = set_if_changed(engine, entry, "isSeparator", QmlValue::Bool(node.separator));
        let _ = set_if_changed(engine, entry, "buttonType", QmlValue::Number(node.button_type as f64));
        let _ = set_if_changed(engine, entry, "checkState", QmlValue::Number(node.check_state as f64));
        let _ = set_if_changed(engine, entry, "hasChildren", QmlValue::Bool(!node.children.is_empty()));
        let child_ids = if node.children.is_empty() {
            Vec::new()
        } else {
            build_menu_entries(engine, entry, &node.children, reg)
        };
        let child_values: Vec<QmlValue> = child_ids.iter().copied().map(QmlValue::Object).collect();
        let model = model_from(child_values);
        let _ = set_if_changed(engine, entry, "children", model);
        reg.borrow_mut().menu_bindings.insert(
            entry,
            MenuBinding {
                command: node.command.clone(),
                desktop_entry: node.desktop_entry,
                desktop_action: node.desktop_action,
                children_model: child_ids,
                has_children: !node.children.is_empty(),
                display_window: None,
            },
        );
        ids.push(entry);
    }
    ids
}

fn update_anchor_menu(
    engine: &mut Engine,
    anchor: ObjectId,
    menu: &QmlValue,
    reg: &MenuReg,
) {
    let old = reg
        .borrow_mut()
        .menu_children
        .remove(&anchor)
        .unwrap_or_default();
    let nodes = menu_nodes_from_value(engine, menu, 0);
    let ids = build_menu_entries(engine, anchor, &nodes, reg);
    for old_child in old {
        if !ids.contains(&old_child) && engine.object(old_child).is_some() {
            engine.destroy_object(old_child);
        }
    }
    // Link menu object to anchor for destroy propagation.
    let menu_obj = menu.as_object();
    {
        let mut state = reg.borrow_mut();
        if let Some(prev) = state.anchor_menus.insert(anchor, menu_obj.unwrap_or(anchor)) {
            if let Some(list) = state.anchors_by_menu.get_mut(&prev) {
                list.retain(|id| *id != anchor);
            }
        }
        if let Some(menu_id) = menu_obj {
            let list = state.anchors_by_menu.entry(menu_id).or_default();
            if !list.contains(&anchor) {
                list.push(anchor);
            }
        }
        state.menu_children.insert(anchor, ids);
    }
    watch_menu_object(engine, anchor, menu_obj, reg);
    let _ = set_if_changed(engine, anchor, "__menuChildren", QmlValue::Array(
        nodes.iter().map(|node| QmlValue::String(node.text.clone())).collect(),
    ));
}

fn rebuild_opener_children(
    engine: &mut Engine,
    opener: ObjectId,
    menu: &QmlValue,
    reg: &MenuReg,
) {
    let old = reg
        .borrow_mut()
        .menu_children
        .remove(&opener)
        .unwrap_or_default();
    let nodes = menu_nodes_from_value(engine, menu, 0);
    let ids = build_menu_entries(engine, opener, &nodes, reg);
    for old_child in old {
        if !ids.contains(&old_child) && engine.object(old_child).is_some() {
            engine.destroy_object(old_child);
        }
    }
    let values: Vec<QmlValue> = ids.iter().copied().map(QmlValue::Object).collect();
    let model = model_from(values);
    let _ = set_if_changed(engine, opener, "children", model);
    let menu_obj = menu.as_object();
    {
        let mut state = reg.borrow_mut();
        state.opener_menus.insert(opener, menu_obj.unwrap_or(opener));
        state.menu_children.insert(opener, ids);
    }
    watch_menu_object(engine, opener, menu_obj, reg);
}

fn watch_menu_object(engine: &mut Engine, owner: ObjectId, menu: Option<ObjectId>, reg: &MenuReg) {
    let Some(menu) = menu.filter(|id| engine.object(*id).is_some()) else {
        return;
    };
    let need = reg.borrow_mut().watched_menus.insert((owner, menu));
    if !need {
        return;
    }
    for prop in ["items", "model", "children", "actions", "menu"] {
        let reg = reg.clone();
        engine.register_native_property_listener(menu, prop, move |engine, _object, _n, _v| {
            let menu_value = engine.get_property(owner, "menu").unwrap_or(QmlValue::Null);
            match engine.type_name(owner) {
                Some("QsMenuOpener") => rebuild_opener_children(engine, owner, &menu_value, &reg),
                Some("QsMenuAnchor") => update_anchor_menu(engine, owner, &menu_value, &reg),
                _ => {}
            }
        });
    }
}

fn display_menu_entry(engine: &mut Engine, entry: ObjectId, args: &[QmlValue]) {
    let parent_window = args.first().and_then(QmlValue::as_object);
    let relative_x = args.get(1).and_then(QmlValue::as_f64).unwrap_or(0.0);
    let relative_y = args.get(2).and_then(QmlValue::as_f64).unwrap_or(0.0);
    let children = engine
        .get_property(entry, "children")
        .ok()
        .and_then(|v| match v {
            QmlValue::Map(map) => map
                .get("values")
                .and_then(|v| v.as_array())
                .map(|a| a.len()),
            _ => None,
        })
        .unwrap_or(0);
    let popup = engine.create_object("PopupWindow", Some(entry));
    let height = 28.0 * children.max(1) as f64;
    let _ = engine.set_property(popup, "visible", QmlValue::Bool(true));
    let _ = engine.set_property(popup, "open", QmlValue::Bool(true));
    let _ = engine.set_property(popup, "implicitWidth", QmlValue::Number(200.0));
    let _ = engine.set_property(popup, "implicitHeight", QmlValue::Number(height));
    let _ = engine.set_property(popup, "width", QmlValue::Number(200.0));
    let _ = engine.set_property(popup, "height", QmlValue::Number(height));
    let _ = engine.set_property(popup, "relativeX", QmlValue::Number(relative_x));
    let _ = engine.set_property(popup, "relativeY", QmlValue::Number(relative_y));
    if let Some(parent) = parent_window {
        let _ = engine.set_property(popup, "parentWindow", QmlValue::Object(parent));
    }
    // Mark linkage in binding? display_menu_entry has no reg; store dynamic.
    let _ = engine.set_property(entry, "__displayWindow", QmlValue::Object(popup));
    let _ = engine.emit_signal(entry, "opened", Vec::new());
}

fn trigger_menu_entry(engine: &mut Engine, entry: ObjectId, shared: &SharedState, reg: &MenuReg) {
    let enabled = bool_prop(engine, entry, "enabled");
    let separator = bool_prop(engine, entry, "isSeparator");
    if !enabled || separator {
        return;
    }
    let binding = reg.borrow().menu_bindings.get(&entry).cloned().unwrap_or_default();
    if binding.has_children && !binding.children_model.is_empty() {
        display_menu_entry(engine, entry, &[]);
        return;
    }
    if !binding.command.is_empty() {
        run_command(shared, &binding.command);
    } else if let Some(action) = binding.desktop_action {
        if engine.object(action).is_some() {
            execute_desktop_object(engine, action, shared);
        }
    } else if let Some(desktop_entry) = binding.desktop_entry {
        if engine.object(desktop_entry).is_some() {
            execute_desktop_object(engine, desktop_entry, shared);
        }
    }
    let _ = engine.emit_signal(entry, "triggered", Vec::new());
    let _ = engine.emit_signal(entry, "closed", Vec::new());
}

fn entity_parent_menu(engine: &Engine, entry: ObjectId) -> Option<ObjectId> {
    let mut cursor = engine.parent(entry);
    while let Some(parent) = cursor {
        if matches!(
            engine.type_name(parent),
            Some("QsMenuAnchor" | "QsMenuOpener" | "QsMenuEntry" | "QsMenuHandle")
        ) {
            return Some(parent);
        }
        cursor = engine.parent(parent);
    }
    None
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn s(value: &str) -> QmlValue {
    QmlValue::String(value.to_string())
}

fn empty_model() -> QmlValue {
    model_from(Vec::new())
}

fn model_from(values: Vec<QmlValue>) -> QmlValue {
    let mut map = BTreeMap::new();
    map.insert("count".into(), QmlValue::Number(values.len() as f64));
    map.insert("values".into(), QmlValue::Array(values));
    QmlValue::Map(map)
}

fn string_prop(engine: &Engine, object: ObjectId, name: &str) -> String {
    engine
        .get_property(object, name)
        .ok()
        .map(|v| v.to_js_string())
        .unwrap_or_default()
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
