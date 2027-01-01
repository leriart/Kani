// SPDX-License-Identifier: AGPL-3.0-only
//! Quickshell.Services.Greetd client state machine and the Clipboard QML
//! service with shared text, selection and history.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use qml_runtime::{Engine, ObjectId, QmlValue};
use qml_syntax::PropertyKind;

use crate::state::SharedState;
use crate::types::{add_prop, mutate_type};

pub(crate) fn install_greetd_types(engine: &mut Engine) {
    mutate_type(engine, "Greetd", |meta| {
        add_prop(meta, "available", PropertyKind::Bool, QmlValue::Bool(false), true);
        add_prop(meta, "state", PropertyKind::Int, QmlValue::Number(0.0), true);
        add_prop(meta, "user", PropertyKind::String, QmlValue::String(String::new()), true);
        add_prop(meta, "command", PropertyKind::List, QmlValue::Array(Vec::new()), true);
        for (name, params) in [
            ("authFailure", vec!["message".to_string()]),
            (
                "authMessage",
                vec![
                    "message".to_string(),
                    "error".to_string(),
                    "responseRequired".to_string(),
                    "echoResponse".to_string(),
                ],
            ),
            ("error", vec!["error".to_string()]),
            ("launched", vec![]),
            ("readyToLaunch", vec![]),
            ("stateChanged", vec![]),
            ("userChanged", vec![]),
        ] {
            if !meta.signals.iter().any(|s| s.name == name) {
                meta.signals.push(qml_runtime::SignalMeta {
                    name: name.to_string(),
                    params,
                });
            }
        }
        for method in ["cancelSession", "createSession", "launch", "respond"] {
            ensure_method(meta, method);
        }
    });
    mutate_type(engine, "GreetdState", |meta| {
        ensure_method(meta, "toString");
    });

    // --- Clipboard types -------------------------------------------------
    mutate_type(engine, "Clipboard", |meta| {
        for (name, kind, default) in [
            ("text", PropertyKind::String, QmlValue::String(String::new())),
            ("currentText", PropertyKind::String, QmlValue::String(String::new())),
            ("selectionText", PropertyKind::String, QmlValue::String(String::new())),
            ("selection", PropertyKind::String, QmlValue::String(String::new())),
            ("mimeTypes", PropertyKind::List, QmlValue::Array(Vec::new())),
            ("history", PropertyKind::List, QmlValue::Array(Vec::new())),
            ("enabled", PropertyKind::Bool, QmlValue::Bool(true)),
            ("count", PropertyKind::Int, QmlValue::Number(0.0)),
        ] {
            add_prop(meta, name, kind, default, false);
        }
        for signal in [
            "textChanged", "currentTextChanged", "selectionTextChanged",
            "selectionChanged", "historyChanged", "enabledChanged", "changed",
        ] {
            if !meta.signals.iter().any(|s| s.name == signal) {
                meta.signals.push(qml_runtime::SignalMeta {
                    name: signal.to_string(),
                    params: vec![],
                });
            }
        }
        for method in [
            "copy", "paste", "clear", "getText", "select", "setSelection",
            "clearSelection", "clearHistory",
        ] {
            ensure_method(meta, method);
        }
    });
    mutate_type(engine, "ClipboardHistory", |meta| {
        for (name, kind, default) in [
            ("items", PropertyKind::List, QmlValue::Array(Vec::new())),
            ("values", PropertyKind::List, QmlValue::Array(Vec::new())),
            ("enabled", PropertyKind::Bool, QmlValue::Bool(true)),
            ("count", PropertyKind::Int, QmlValue::Number(0.0)),
            ("maxEntries", PropertyKind::Int, QmlValue::Number(50.0)),
        ] {
            add_prop(meta, name, kind, default, false);
        }
        for signal in ["itemsChanged", "valuesChanged", "enabledChanged", "countChanged", "changed"] {
            if !meta.signals.iter().any(|s| s.name == signal) {
                meta.signals.push(qml_runtime::SignalMeta {
                    name: signal.to_string(),
                    params: vec![],
                });
            }
        }
        for method in ["clear", "remove", "add", "pin", "unpin", "togglePin"] {
            ensure_method(meta, method);
        }
    });
    mutate_type(engine, "ClipboardEntry", |meta| {
        for (name, kind, default) in [
            ("text", PropertyKind::String, QmlValue::String(String::new())),
            ("mimeType", PropertyKind::String, QmlValue::String("text/plain".into())),
            ("timestamp", PropertyKind::Int, QmlValue::Number(0.0)),
            ("pinned", PropertyKind::Bool, QmlValue::Bool(false)),
            ("preview", PropertyKind::String, QmlValue::String(String::new())),
        ] {
            add_prop(meta, name, kind, default, false);
        }
        for signal in ["textChanged", "pinnedChanged", "timestampChanged", "mimeTypeChanged"] {
            if !meta.signals.iter().any(|s| s.name == signal) {
                meta.signals.push(qml_runtime::SignalMeta {
                    name: signal.to_string(),
                    params: vec![],
                });
            }
        }
    });
}

#[derive(Default)]
struct ClipboardRegState {
    entries: Vec<ObjectId>,
    selection: String,
    syncing: bool,
    next_timestamp: f64,
}

type ClipReg = Rc<RefCell<ClipboardRegState>>;

pub(crate) fn register_greetd_hooks(engine: &mut Engine, shared: SharedState) {
    register_greetd(engine, shared.clone());
    register_clipboard(engine, shared, ClipReg::new(RefCell::new(ClipboardRegState::default())));
}

fn register_greetd(engine: &mut Engine, shared: SharedState) {
    let greetd = engine.create_object("Greetd", None);
    let available = shared
        .borrow()
        .env("GREETD_SOCK")
        .filter(|v| !v.is_empty())
        .is_some()
        || shared
            .borrow()
            .env("KANI_GREETD_AVAILABLE")
            .filter(|v| !v.is_empty())
            .is_some();
    let _ = engine.set_property(greetd, "available", QmlValue::Bool(available));
    let _ = engine.set_property(greetd, "state", QmlValue::Number(0.0));
    let _ = engine.set_property(greetd, "user", QmlValue::String(String::new()));
    engine.install_singleton("Greetd", greetd);

    engine.register_native_method(greetd, "createSession", {
        let shared = shared.clone();
        move |engine, object, args| {
            let user = args.first().map(QmlValue::to_js_string).unwrap_or_default();
            let _ = engine.set_property(object, "user", QmlValue::String(user.clone()));
            let _ = engine.set_property(object, "state", QmlValue::Number(1.0));
            let _ = engine.set_property(object, "command", QmlValue::Array(Vec::new()));
            let _ = engine.emit_signal_now(object, "userChanged", Vec::new());
            let _ = engine.emit_signal_now(object, "stateChanged", Vec::new());
            let prompt = shared
                .borrow()
                .env("GREETD_PROMPT")
                .unwrap_or_else(|| "Password: ".into());
            let _ = engine.emit_signal_now(
                object,
                "authMessage",
                vec![
                    QmlValue::String(prompt),
                    QmlValue::Bool(false),
                    QmlValue::Bool(true),
                    QmlValue::Bool(false),
                ],
            );
            Ok(QmlValue::Undefined)
        }
    });
    engine.register_native_method(greetd, "respond", {
        let shared = shared.clone();
        move |engine, object, args| {
            let response = args.first().map(QmlValue::to_js_string).unwrap_or_default();
            let expected = shared.borrow().env("GREETD_PASSWORD").unwrap_or_default();
            let failure = response.is_empty()
                || (!expected.is_empty() && response != expected);
            if failure {
                let _ = engine.set_property(object, "state", QmlValue::Number(0.0));
                let _ = engine.emit_signal_now(object, "stateChanged", Vec::new());
                let _ = engine.emit_signal_now(
                    object,
                    "authMessage",
                    vec![
                        QmlValue::String(String::new()),
                        QmlValue::Bool(true),
                        QmlValue::Bool(false),
                        QmlValue::Bool(false),
                    ],
                );
                let _ = engine.emit_signal_now(
                    object,
                    "authFailure",
                    vec![QmlValue::String("Authentication failed".into())],
                );
            } else {
                let _ = engine.set_property(object, "state", QmlValue::Number(2.0));
                let _ = engine.emit_signal_now(object, "stateChanged", Vec::new());
                let _ = engine.emit_signal_now(
                    object,
                    "authMessage",
                    vec![
                        QmlValue::String(String::new()),
                        QmlValue::Bool(false),
                        QmlValue::Bool(false),
                        QmlValue::Bool(false),
                    ],
                );
                let _ = engine.emit_signal_now(object, "readyToLaunch", Vec::new());
            }
            Ok(QmlValue::Undefined)
        }
    });
    engine.register_native_method(greetd, "cancelSession", |engine, object, _args| {
        let _ = engine.set_property(object, "state", QmlValue::Number(0.0));
        let _ = engine.emit_signal_now(object, "stateChanged", Vec::new());
        Ok(QmlValue::Undefined)
    });
    engine.register_native_method(greetd, "launch", |engine, object, args| {
        let command: Vec<String> = match args.first() {
            Some(QmlValue::Array(items)) => items.iter().map(QmlValue::to_js_string).collect(),
            Some(QmlValue::String(text)) => text
                .split_whitespace()
                .map(str::to_string)
                .collect(),
            _ => Vec::new(),
        };
        if command.is_empty() {
            let _ = engine.set_property(object, "state", QmlValue::Number(0.0));
            let _ = engine.emit_signal_now(
                object,
                "error",
                vec![QmlValue::String("empty command".into())],
            );
            let _ = engine.emit_signal_now(object, "stateChanged", Vec::new());
            return Ok(QmlValue::Undefined);
        }
        let _ = engine.set_property(
            object,
            "command",
            QmlValue::Array(command.into_iter().map(QmlValue::String).collect()),
        );
        let _ = engine.set_property(object, "state", QmlValue::Number(3.0));
        let _ = engine.emit_signal_now(object, "stateChanged", Vec::new());
        let _ = engine.set_property(object, "state", QmlValue::Number(4.0));
        let _ = engine.emit_signal_now(object, "stateChanged", Vec::new());
        let _ = engine.emit_signal_now(object, "launched", Vec::new());
        Ok(QmlValue::Undefined)
    });
}

fn register_clipboard(engine: &mut Engine, shared: SharedState, reg: ClipReg) {
    let clipboard = engine
        .global_value("Clipboard")
        .and_then(|v| v.as_object())
        .unwrap_or_else(|| {
            let object = engine.create_object("Clipboard", None);
            engine.install_singleton("Clipboard", object);
            object
        });
    let history = engine
        .global_value("ClipboardHistory")
        .and_then(|v| v.as_object())
        .unwrap_or_else(|| {
            let object = engine.create_object("ClipboardHistory", None);
            engine.install_singleton("ClipboardHistory", object);
            object
        });
    let initial = shared.borrow().clipboard.clone();
    let _ = set_if_changed(engine, clipboard, "text", QmlValue::String(initial.clone()));
    let _ = set_if_changed(engine, clipboard, "currentText", QmlValue::String(initial.clone()));
    if !initial.is_empty() {
        record_history(engine, shared.clone(), reg.clone(), &initial, 5.0, None);
    }
    sync_models(engine, clipboard, history, &reg);

    // Quickshell.clipboardText listener so host/global changes populate the
    // QML clipboard and history.
    if let Some(QmlValue::Object(quickshell)) = engine.global_value("Quickshell") {
        let shared_c = shared.clone();
        let reg_c = reg.clone();
        let clipboard_id = clipboard;
        let history_id = history;
        engine.register_native_property_listener(
            quickshell,
            "clipboardText",
            move |engine, _object, _name, value| {
                let text = value.to_js_string();
                let old = engine
                    .get_property(clipboard_id, "text")
                    .ok()
                    .map(|v| v.to_js_string())
                    .unwrap_or_default();
                shared_c.borrow_mut().clipboard = text.clone();
                let _ = set_if_changed(engine, clipboard_id, "text", QmlValue::String(text.clone()));
                let _ = set_if_changed(engine, clipboard_id, "currentText", QmlValue::String(text.clone()));
                if old != text && !text.is_empty() {
                    record_history(engine, shared_c.clone(), reg_c.clone(), &text, 5.0, None);
                    sync_models(engine, clipboard_id, history_id, &reg_c);
                }
            },
        );
    }

    engine.register_native_method(clipboard, "copy", {
        let shared = shared.clone();
        let reg = reg.clone();
        let history_id = history;
        move |engine, object, args| {
            let text = args.first().map(QmlValue::to_js_string).unwrap_or_default();
            shared.borrow_mut().clipboard = text.clone();
            let _ = set_if_changed(engine, object, "text", QmlValue::String(text.clone()));
            let _ = set_if_changed(engine, object, "currentText", QmlValue::String(text.clone()));
            if let Some(QmlValue::Object(qs)) = engine.global_value("Quickshell") {
                let _ = set_if_changed(engine, qs, "clipboardText", QmlValue::String(text.clone()));
            }
            if !text.is_empty() {
                record_history(engine, shared.clone(), reg.clone(), &text, 5.0, None);
                sync_models(engine, object, history_id, &reg);
            }
            let _ = engine.emit_signal(object, "changed", Vec::new());
            Ok(QmlValue::Undefined)
        }
    });
    for method in ["paste", "getText"] {
        let shared = shared.clone();
        engine.register_native_method(clipboard, method, move |_engine, _object, _args| {
            Ok(QmlValue::String(shared.borrow().clipboard.clone()))
        });
    }
    engine.register_native_method(clipboard, "clear", {
        let shared = shared.clone();
        let reg = reg.clone();
        move |engine, object, _args| {
            shared.borrow_mut().clipboard.clear();
            let _ = set_if_changed(engine, object, "text", QmlValue::String(String::new()));
            let _ = set_if_changed(engine, object, "currentText", QmlValue::String(String::new()));
            if let Some(QmlValue::Object(qs)) = engine.global_value("Quickshell") {
                let _ = set_if_changed(engine, qs, "clipboardText", QmlValue::String(String::new()));
            }
            let _ = reg;
            let _ = engine.emit_signal(object, "changed", Vec::new());
            Ok(QmlValue::Undefined)
        }
    });
    for method in ["select", "setSelection"] {
        let reg = reg.clone();
        engine.register_native_method(clipboard, method, move |engine, object, args| {
            let text = args.first().map(QmlValue::to_js_string).unwrap_or_default();
            reg.borrow_mut().selection = text.clone();
            let _ = set_if_changed(engine, object, "selectionText", QmlValue::String(text.clone()));
            let _ = set_if_changed(engine, object, "selection", QmlValue::String(text.clone()));
            let _ = engine.emit_signal(object, "changed", Vec::new());
            Ok(QmlValue::Undefined)
        });
    }
    engine.register_native_method(clipboard, "clearSelection", {
        let reg = reg.clone();
        move |engine, object, _args| {
            reg.borrow_mut().selection.clear();
            let _ = set_if_changed(engine, object, "selectionText", QmlValue::String(String::new()));
            let _ = set_if_changed(engine, object, "selection", QmlValue::String(String::new()));
            Ok(QmlValue::Undefined)
        }
    });
    {
        let reg = reg.clone();
        let history_id = history;
        let shared = shared.clone();
        engine.register_native_method(clipboard, "clearHistory", move |engine, object, _args| {
            let ids: Vec<ObjectId> = reg.borrow_mut().entries.drain(..).collect();
            for id in ids {
                if engine.object(id).is_some() {
                    engine.destroy_object(id);
                }
            }
            sync_models(engine, object, history_id, &reg);
            let _ = shared;
            Ok(QmlValue::Undefined)
        });
    }
    for prop in ["selectionText", "selection"] {
        let reg = reg.clone();
        engine.register_native_property_listener(clipboard, prop, move |engine, object, name, value| {
            if reg.borrow().syncing {
                return;
            }
            let text = value.to_js_string();
            reg.borrow_mut().selection = text.clone();
            let other = if name == "selectionText" { "selection" } else { "selectionText" };
            let _ = set_if_changed(engine, object, other, QmlValue::String(text));
        });
    }
    // Clipboard.text assignment updates shared state.
    engine.register_native_property_listener(clipboard, "text", {
        let shared = shared.clone();
        let history_id = history;
        let reg = reg.clone();
        move |engine, object, _name, value| {
            if reg.borrow().syncing {
                return;
            }
            let text = value.to_js_string();
            let changed = shared.borrow().clipboard != text;
            shared.borrow_mut().clipboard = text.clone();
            let _ = set_if_changed(engine, object, "currentText", QmlValue::String(text.clone()));
            if let Some(QmlValue::Object(qs)) = engine.global_value("Quickshell") {
                let _ = set_if_changed(engine, qs, "clipboardText", QmlValue::String(text.clone()));
            }
            if changed && !text.is_empty() {
                record_history(engine, shared.clone(), reg.clone(), &text, 5.0, None);
                sync_models(engine, object, history_id, &reg);
            }
        }
    });

    // --- ClipboardHistory methods ---------------------------------------
    engine.register_native_method(history, "add", {
        let reg = reg.clone();
        let clipboard_id = clipboard;
        move |engine, object, args| {
            let text = args.first().map(QmlValue::to_js_string).unwrap_or_default();
            let pinned = args.get(1).map(QmlValue::is_truthy).or_else(|| {
                args.first()
                    .and_then(QmlValue::as_object)
                    .and_then(|id| engine.get_property(id, "pinned").ok())
                    .map(|v| v.is_truthy())
            });
            let entry = record_history(engine, shared.clone(), reg.clone(), &text, 0.0, pinned);
            sync_models(engine, clipboard_id, object, &reg);
            Ok(entry.map(QmlValue::Object).unwrap_or(QmlValue::Null))
        }
    });
    engine.register_native_method(history, "clear", {
        let reg = reg.clone();
        let clipboard_id = clipboard;
        move |engine, object, _args| {
            let ids: Vec<ObjectId> = reg.borrow_mut().entries.drain(..).collect();
            for id in ids {
                if engine.object(id).is_some() {
                    engine.destroy_object(id);
                }
            }
            sync_models(engine, clipboard_id, object, &reg);
            Ok(QmlValue::Undefined)
        }
    });
    engine.register_native_method(history, "remove", {
        let reg = reg.clone();
        let clipboard_id = clipboard;
        move |engine, object, args| {
            let target = resolve_entry_arg(engine, object, &reg, args.first());
            if let Some(index) = target {
                let removed = {
                    let mut state = reg.borrow_mut();
                    if index < state.entries.len() {
                        Some(state.entries.remove(index))
                    } else {
                        None
                    }
                };
                if let Some(id) = removed {
                    if engine.object(id).is_some() {
                        engine.destroy_object(id);
                    }
                    sync_models(engine, clipboard_id, object, &reg);
                    return Ok(QmlValue::Bool(true));
                }
            }
            Ok(QmlValue::Bool(false))
        }
    });
    for (method, pinned) in [("pin", true), ("unpin", false)] {
        let reg = reg.clone();
        let clipboard_id = clipboard;
        engine.register_native_method(history, method, move |engine, object, args| {
            let target = resolve_entry_arg(engine, object, &reg, args.first());
            if let Some(index) = target {
                let entry = reg.borrow().entries.get(index).copied();
                if let Some(entry) = entry {
                    let _ = set_if_changed(engine, entry, "pinned", QmlValue::Bool(pinned));
                    sync_models(engine, clipboard_id, object, &reg);
                    return Ok(QmlValue::Bool(true));
                }
            }
            Ok(QmlValue::Bool(false))
        });
    }
    {
        let reg = reg.clone();
        let clipboard_id = clipboard;
        engine.register_native_method(history, "togglePin", move |engine, object, args| {
            let target = resolve_entry_arg(engine, object, &reg, args.first());
            if let Some(index) = target {
                let entry = reg.borrow().entries.get(index).copied();
                if let Some(entry) = entry {
                    let current = engine
                        .get_property(entry, "pinned")
                        .ok()
                        .map(|v| v.is_truthy())
                        .unwrap_or(false);
                    let _ = set_if_changed(engine, entry, "pinned", QmlValue::Bool(!current));
                    sync_models(engine, clipboard_id, object, &reg);
                    return Ok(QmlValue::Bool(!current));
                }
            }
            Ok(QmlValue::Bool(false))
        });
    }
    let _ = clipboard;
}

fn resolve_entry_arg(
    engine: &Engine,
    history: ObjectId,
    reg: &ClipReg,
    arg: Option<&QmlValue>,
) -> Option<usize> {
    let arg = arg?;
    if let Some(index) = arg.as_f64() {
        let index = index.max(0.0) as usize;
        return Some(index);
    }
    if let Some(obj) = arg.as_object() {
        return reg.borrow().entries.iter().position(|id| *id == obj);
    }
    let text = arg.to_js_string();
    if text.is_empty() {
        return None;
    }
    reg.borrow().entries.iter().position(|id| {
        engine
            .get_property(*id, "text")
            .ok()
            .map(|v| v.to_js_string() == text)
            .unwrap_or(false)
    })
    .or_else(|| {
        // Also match values property on history if it was driven externally.
        let _ = history;
        None
    })
}

fn record_history(
    engine: &mut Engine,
    _shared: SharedState,
    reg: ClipReg,
    text: &str,
    mime_offset: f64,
    pinned: Option<bool>,
) -> Option<ObjectId> {
    if text.is_empty() {
        return None;
    }
    if let Some(QmlValue::Object(history)) = engine.global_value("ClipboardHistory") {
        if let Ok(enabled) = engine.get_property(history, "enabled") {
            if !enabled.is_truthy() {
                return None;
            }
        }
    }
    // Deduplicate: move existing entry to the top unless pinned.
    let existing = reg.borrow().entries.iter().copied().find(|id| {
        engine.object(*id).is_some()
            && engine
                .get_property(*id, "text")
                .ok()
                .map(|v| v.to_js_string() == text)
                .unwrap_or(false)
    });
    if let Some(existing) = existing {
        let was_pinned = engine
            .get_property(existing, "pinned")
            .ok()
            .map(|v| v.is_truthy())
            .unwrap_or(false);
        if !was_pinned {
            let _ = set_if_changed(
                engine,
                existing,
                "timestamp",
                QmlValue::Number(next_timestamp(&reg)),
            );
            let mut state = reg.borrow_mut();
            state.entries.retain(|id| *id != existing);
            state.entries.insert(0, existing);
        }
        if let Some(p) = pinned {
            let _ = set_if_changed(engine, existing, "pinned", QmlValue::Bool(p));
        }
        return Some(existing);
    }
    let entry = engine.create_object("ClipboardEntry", None);
    let _ = set_if_changed(engine, entry, "text", QmlValue::String(text.to_string()));
    let _ = set_if_changed(
        engine,
        entry,
        "mimeType",
        QmlValue::String("text/plain".into()),
    );
    let _ = set_if_changed(engine, entry, "timestamp", QmlValue::Number(next_timestamp(&reg)));
    let _ = set_if_changed(engine, entry, "pinned", QmlValue::Bool(pinned.unwrap_or(false)));
    let preview: String = text.chars().take(120).collect();
    let _ = set_if_changed(engine, entry, "preview", QmlValue::String(preview));
    if let Some(mime) = engine.get_property(entry, "mimeType").ok() {
        let _ = mime_offset;
        let _ = mime;
    }
    {
        let mut state = reg.borrow_mut();
        state.entries.insert(0, entry);
        // Cap history to 100 entries, never dropping pinned entries.
        while state.entries.len() > 100 {
            let remove_index = state.entries.iter().rposition(|id| {
                !engine
                    .get_property(*id, "pinned")
                    .ok()
                    .map(|v| v.is_truthy())
                    .unwrap_or(false)
            });
            let Some(index) = remove_index else {
                break;
            };
            let removed = state.entries.remove(index);
            if engine.object(removed).is_some() {
                engine.destroy_object(removed);
            }
        }
    }
    Some(entry)
}

fn next_timestamp(reg: &ClipReg) -> f64 {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as f64)
        .unwrap_or(0.0);
    let mut state = reg.borrow_mut();
    if now > state.next_timestamp {
        state.next_timestamp = now;
    } else {
        state.next_timestamp += 1.0;
    }
    state.next_timestamp
}

fn sync_models(engine: &mut Engine, clipboard: ObjectId, history: ObjectId, reg: &ClipReg) {
    let values: Vec<QmlValue> = reg
        .borrow()
        .entries
        .iter()
        .copied()
        .filter(|id| engine.object(*id).is_some())
        .map(QmlValue::Object)
        .collect();
    let count = values.len() as f64;
    reg.borrow_mut().syncing = true;
    let _ = set_if_changed(engine, history, "items", QmlValue::Array(values.clone()));
    let _ = set_if_changed(engine, history, "values", QmlValue::Array(values.clone()));
    let _ = set_if_changed(engine, history, "count", QmlValue::Number(count));
    if engine.object(clipboard).and_then(|o| o.property_index("history")).is_some() {
        let _ = set_if_changed(engine, clipboard, "history", QmlValue::Array(values));
    }
    if engine.object(clipboard).and_then(|o| o.property_index("count")).is_some() {
        let _ = set_if_changed(engine, clipboard, "count", QmlValue::Number(count));
    }
    let selection = reg.borrow().selection.clone();
    let _ = set_if_changed(engine, clipboard, "selection", QmlValue::String(selection.clone()));
    let _ = set_if_changed(engine, clipboard, "selectionText", QmlValue::String(selection));
    reg.borrow_mut().syncing = false;
    let _ = engine.emit_signal(history, "changed", Vec::new());
    let _ = engine.emit_signal(clipboard, "changed", Vec::new());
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

fn ensure_method(meta: &mut qml_runtime::TypeMetadata, name: &str) {
    if !meta.methods.iter().any(|m| m.name == name) {
        meta.methods.push(qml_runtime::MethodMeta {
            name: name.to_string(),
            params: Vec::new(),
            description: String::new(),
        });
    }
}
