// SPDX-License-Identifier: AGPL-3.0-only
//! QtQuick.Dialogs and Qt.labs.platform dialog adapters.
//!
//! Dialogs are headless and deterministic. A [`DialogBackend`] can be injected
//! through [`crate::RuntimeConfig`] or the runtime helper methods; queued
//! selections are consumed on `open()`. Without queued values, `open()` keeps
//! the QML-provided selection and waits for `accept()`/`reject()`.

use std::cell::RefCell;
use std::collections::{BTreeMap, VecDeque};
use std::rc::Rc;

use qml_runtime::{Engine, ObjectId, QmlValue, MethodMeta, SignalMeta};
use qml_syntax::PropertyKind;

use crate::state::SharedState;
use crate::types::{add_prop, install_enum, mutate_type};

/// One selectable font returned by the deterministic dialog backend.
#[derive(Debug, Clone, PartialEq)]
pub struct DialogFontSelection {
    pub family: String,
    pub point_size: f64,
    pub bold: bool,
    pub italic: bool,
}

impl Default for DialogFontSelection {
    fn default() -> Self {
        Self {
            family: "sans-serif".into(),
            point_size: 10.0,
            bold: false,
            italic: false,
        }
    }
}

impl DialogFontSelection {
    pub fn new(family: impl Into<String>, point_size: f64) -> Self {
        Self {
            family: family.into(),
            point_size,
            bold: false,
            italic: false,
        }
    }

    pub fn to_qml(&self) -> QmlValue {
        let mut map = BTreeMap::new();
        map.insert("family".into(), QmlValue::String(self.family.clone()));
        map.insert("pointSize".into(), QmlValue::Number(self.point_size));
        map.insert("pixelSize".into(), QmlValue::Number(-1.0));
        map.insert("bold".into(), QmlValue::Bool(self.bold));
        map.insert("italic".into(), QmlValue::Bool(self.italic));
        map.insert("weight".into(), QmlValue::Number(if self.bold { 700.0 } else { 400.0 }));
        map.insert("underline".into(), QmlValue::Bool(false));
        map.insert("strikeout".into(), QmlValue::Bool(false));
        QmlValue::Map(map)
    }
}

/// Injectable deterministic backend for all supported dialogs.
#[derive(Debug, Clone, Default)]
pub struct DialogBackend {
    /// Automatically accept an opened dialog after applying a queued result.
    pub auto_accept: bool,
    /// Queued `selectedFiles` lists for `FileDialog`.
    pub files: Vec<Vec<String>>,
    /// Queued `selectedFolder` values for `FolderDialog`.
    pub folders: Vec<String>,
    /// Queued `selectedColor` values for `ColorDialog`.
    pub colors: Vec<String>,
    /// Queued `selectedFont` values for `FontDialog`.
    pub fonts: Vec<DialogFontSelection>,
    /// Queued clicked button codes for `MessageDialog`.
    pub message_buttons: Vec<i32>,
}

impl DialogBackend {
    pub fn with_auto_accept(mut self, enabled: bool) -> Self {
        self.auto_accept = enabled;
        self
    }

    pub fn with_file_selection(mut self, files: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.files.push(files.into_iter().map(Into::into).collect());
        self
    }

    pub fn with_folder_selection(mut self, folder: impl Into<String>) -> Self {
        self.folders.push(folder.into());
        self
    }

    pub fn with_color_selection(mut self, color: impl Into<String>) -> Self {
        self.colors.push(color.into());
        self
    }

    pub fn with_font_selection(mut self, font: DialogFontSelection) -> Self {
        self.fonts.push(font);
        self
    }

    pub fn with_message_button(mut self, button: i32) -> Self {
        self.message_buttons.push(button);
        self
    }
}

/// Mutable per-runtime dialog queues.
#[derive(Debug, Clone, Default)]
pub(crate) struct DialogState {
    pub auto_accept: bool,
    pub files: VecDeque<Vec<String>>,
    pub folders: VecDeque<String>,
    pub colors: VecDeque<String>,
    pub fonts: VecDeque<DialogFontSelection>,
    pub message_buttons: VecDeque<i32>,
}

impl DialogState {
    pub fn from_backend(backend: &DialogBackend) -> Self {
        Self {
            auto_accept: backend.auto_accept,
            files: backend.files.iter().cloned().collect(),
            folders: backend.folders.iter().cloned().collect(),
            colors: backend.colors.iter().cloned().collect(),
            fonts: backend.fonts.iter().cloned().collect(),
            message_buttons: backend.message_buttons.iter().copied().collect(),
        }
    }

    pub fn set_backend(&mut self, backend: &DialogBackend) {
        *self = Self::from_backend(backend);
    }

    pub fn push_files(&mut self, files: Vec<String>) {
        self.files.push_back(files);
    }

    pub fn push_folder(&mut self, folder: String) {
        self.folders.push_back(folder);
    }

    pub fn push_color(&mut self, color: String) {
        self.colors.push_back(color);
    }

    pub fn push_font(&mut self, font: DialogFontSelection) {
        self.fonts.push_back(font);
    }

    pub fn push_message_button(&mut self, button: i32) {
        self.message_buttons.push_back(button);
    }
}

fn ensure_prop(meta: &mut qml_runtime::TypeMetadata, name: &str, kind: PropertyKind, default: QmlValue, readonly: bool) {
    if let Some(prop) = meta.properties.iter_mut().find(|p| p.name == name) {
        prop.kind = kind;
        prop.default = default;
        prop.readonly = readonly;
    } else {
        add_prop(meta, name, kind, default, readonly);
    }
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

fn dialog_base(engine: &mut Engine, name: &str) {
    mutate_type(engine, name, |meta| {
        if meta.default_property.is_none() {
            meta.default_property = Some("data".into());
        }
        for (prop, kind, value) in [
            ("title", PropertyKind::String, QmlValue::String(String::new())),
            ("visible", PropertyKind::Bool, QmlValue::Bool(false)),
            ("open", PropertyKind::Bool, QmlValue::Bool(false)),
            ("modal", PropertyKind::Bool, QmlValue::Bool(true)),
            ("modality", PropertyKind::Int, QmlValue::Number(0.0)),
            ("parent", PropertyKind::Var, QmlValue::Undefined),
            ("x", PropertyKind::Real, QmlValue::Number(0.0)),
            ("y", PropertyKind::Real, QmlValue::Number(0.0)),
            ("width", PropertyKind::Real, QmlValue::Number(0.0)),
            ("height", PropertyKind::Real, QmlValue::Number(0.0)),
            ("acceptLabel", PropertyKind::String, QmlValue::String(String::new())),
            ("rejectLabel", PropertyKind::String, QmlValue::String(String::new())),
            ("options", PropertyKind::Int, QmlValue::Number(0.0)),
        ] {
            ensure_prop(meta, prop, kind, value, false);
        }
        for signal in ["accepted", "rejected", "opened", "closed"] {
            ensure_signal(meta, signal, &[]);
        }
        for method in ["open", "close", "accept", "reject"] {
            ensure_method(meta, method, &[]);
        }
    });
}

pub(crate) fn install_dialog_types(engine: &mut Engine) {
    dialog_base(engine, "FileDialog");
    mutate_type(engine, "FileDialog", |meta| {
        for (prop, kind, value) in [
            ("fileMode", PropertyKind::Int, QmlValue::Number(0.0)),
            ("selectedFile", PropertyKind::String, QmlValue::String(String::new())),
            ("selectedFiles", PropertyKind::List, QmlValue::Array(Vec::new())),
            ("currentFolder", PropertyKind::String, QmlValue::String(String::new())),
            ("currentFile", PropertyKind::String, QmlValue::String(String::new())),
            ("folder", PropertyKind::String, QmlValue::String(String::new())),
            ("nameFilters", PropertyKind::List, QmlValue::Array(Vec::new())),
            ("selectedNameFilter", PropertyKind::String, QmlValue::String(String::new())),
            ("defaultSuffix", PropertyKind::String, QmlValue::String(String::new())),
            ("sidebarVisible", PropertyKind::Bool, QmlValue::Bool(true)),
        ] {
            ensure_prop(meta, prop, kind, value, false);
        }
        for (signal, params) in [
            ("accepted", vec![]),
            ("rejected", vec![]),
            ("opened", vec![]),
            ("closed", vec![]),
            ("fileSelected", vec!["file"]),
            ("filesSelected", vec!["files"]),
            ("currentFolderChanged", vec![]),
            ("selectedFileChanged", vec![]),
            ("selectedFilesChanged", vec![]),
            ("selectedNameFilterChanged", vec![]),
        ] {
            ensure_signal(meta, signal, &params);
        }
        ensure_method(meta, "setSelectedFile", &["file"]);
    });

    dialog_base(engine, "FolderDialog");
    mutate_type(engine, "FolderDialog", |meta| {
        for (prop, kind, value) in [
            ("selectedFolder", PropertyKind::String, QmlValue::String(String::new())),
            ("currentFolder", PropertyKind::String, QmlValue::String(String::new())),
            ("folder", PropertyKind::String, QmlValue::String(String::new())),
        ] {
            ensure_prop(meta, prop, kind, value, false);
        }
        for (signal, params) in [
            ("accepted", vec![]),
            ("rejected", vec![]),
            ("opened", vec![]),
            ("closed", vec![]),
            ("folderSelected", vec!["folder"]),
            ("selectedFolderChanged", vec![]),
        ] {
            ensure_signal(meta, signal, &params);
        }
    });

    dialog_base(engine, "ColorDialog");
    mutate_type(engine, "ColorDialog", |meta| {
        for (prop, kind, value) in [
            ("selectedColor", PropertyKind::Color, QmlValue::String("#000000".into())),
            ("currentColor", PropertyKind::Color, QmlValue::String("#000000".into())),
            ("color", PropertyKind::Color, QmlValue::String("#000000".into())),
            ("showAlphaChannel", PropertyKind::Bool, QmlValue::Bool(true)),
            ("allowCustomColors", PropertyKind::Bool, QmlValue::Bool(true)),
        ] {
            ensure_prop(meta, prop, kind, value, false);
        }
        for (signal, params) in [
            ("accepted", vec![]),
            ("rejected", vec![]),
            ("opened", vec![]),
            ("closed", vec![]),
            ("colorSelected", vec!["color"]),
            ("selectedColorChanged", vec![]),
            ("currentColorChanged", vec![]),
        ] {
            ensure_signal(meta, signal, &params);
        }
    });

    dialog_base(engine, "MessageDialog");
    mutate_type(engine, "MessageDialog", |meta| {
        for (prop, kind, value) in [
            ("text", PropertyKind::String, QmlValue::String(String::new())),
            ("informativeText", PropertyKind::String, QmlValue::String(String::new())),
            ("detailedText", PropertyKind::String, QmlValue::String(String::new())),
            ("buttons", PropertyKind::Int, QmlValue::Number(1024.0)),
            ("standardButtons", PropertyKind::Int, QmlValue::Number(1024.0)),
            ("defaultButton", PropertyKind::Int, QmlValue::Number(1024.0)),
            ("icon", PropertyKind::Int, QmlValue::Number(0.0)),
            ("result", PropertyKind::Int, QmlValue::Number(0.0)),
            ("informativeTextColor", PropertyKind::Color, QmlValue::String("#202020".into())),
            ("textColor", PropertyKind::Color, QmlValue::String("#202020".into())),
        ] {
            ensure_prop(meta, prop, kind, value, false);
        }
        for (signal, params) in [
            ("accepted", vec![]),
            ("rejected", vec![]),
            ("applied", vec![]),
            ("discarded", vec![]),
            ("helpRequested", vec![]),
            ("opened", vec![]),
            ("closed", vec![]),
            ("buttonClicked", vec!["button"]),
            ("resultChanged", vec![]),
        ] {
            ensure_signal(meta, signal, &params);
        }
        for (method, params) in [
            ("open", vec![]),
            ("close", vec![]),
            ("accept", vec![]),
            ("reject", vec![]),
            ("clickButton", vec!["button"]),
            ("done", vec!["result"]),
        ] {
            ensure_method(meta, method, &params);
        }
    });

    dialog_base(engine, "FontDialog");
    mutate_type(engine, "FontDialog", |meta| {
        for (prop, kind, value) in [
            ("selectedFont", PropertyKind::Var, QmlValue::Map(BTreeMap::new())),
            ("currentFont", PropertyKind::Var, QmlValue::Map(BTreeMap::new())),
            ("font", PropertyKind::Var, QmlValue::Map(BTreeMap::new())),
            ("monospacedFonts", PropertyKind::Bool, QmlValue::Bool(false)),
            ("proportionalFonts", PropertyKind::Bool, QmlValue::Bool(false)),
            ("scalableFonts", PropertyKind::Bool, QmlValue::Bool(false)),
            ("nonScalableFonts", PropertyKind::Bool, QmlValue::Bool(false)),
        ] {
            ensure_prop(meta, prop, kind, value, false);
        }
        for (signal, params) in [
            ("accepted", vec![]),
            ("rejected", vec![]),
            ("opened", vec![]),
            ("closed", vec![]),
            ("fontSelected", vec!["font"]),
            ("selectedFontChanged", vec![]),
            ("currentFontChanged", vec![]),
        ] {
            ensure_signal(meta, signal, &params);
        }
    });

    install_dialog_enums(engine);
}

fn install_dialog_enums(engine: &mut Engine) {
    let file_options = &[
        ("DontConfirmOverwrite", 1.0),
        ("DontUseNativeDialog", 2.0),
        ("ReadOnly", 4.0),
        ("HideNameFilterDetails", 8.0),
        ("ShowDirsOnly", 16.0),
        ("AcceptOpen", 0.0),
        ("AcceptSave", 1.0),
    ];
    let mut file_mode = vec![
        ("OpenFile", 0.0),
        ("SaveFile", 1.0),
        ("AnyFile", 0.0),
        ("ExistingFile", 1.0),
        ("Directory", 2.0),
        ("ExistingFiles", 3.0),
    ];
    file_mode.extend_from_slice(file_options);
    install_enum(engine, "FileDialog", &file_mode);
    install_enum(engine, "FolderDialog", &[
        ("ShowDirsOnly", 16.0),
        ("DontUseNativeDialog", 2.0),
        ("DontResolveSymlinks", 8.0),
        ("ReadOnly", 4.0),
    ]);
    install_enum(engine, "ColorDialog", &[
        ("ShowAlphaChannel", 1.0),
        ("NoEyeDropperButton", 2.0),
        ("DontUseNativeDialog", 4.0),
        ("NoPreview", 8.0),
        ("DontUseNativeDialogLegacy", 2.0),
    ]);
    install_enum(engine, "FontDialog", &[
        ("NoFontMerging", 1.0),
        ("ScalableFonts", 2.0),
        ("NonScalableFonts", 4.0),
        ("MonospacedFonts", 8.0),
        ("ProportionalFonts", 16.0),
        ("DontUseNativeDialog", 32.0),
    ]);
    let button_entries = &[
        ("NoButton", 0.0),
        ("Ok", 1024.0),
        ("Save", 2048.0),
        ("SaveAll", 4096.0),
        ("Open", 8192.0),
        ("Yes", 16384.0),
        ("YesToAll", 32768.0),
        ("No", 65536.0),
        ("NoToAll", 131072.0),
        ("Abort", 262144.0),
        ("Retry", 524288.0),
        ("Ignore", 1048576.0),
        ("Close", 2097152.0),
        ("Cancel", 4194304.0),
        ("Discard", 8388608.0),
        ("Help", 16777216.0),
        ("Apply", 33554432.0),
        ("Reset", 67108864.0),
        ("RestoreDefaults", 134217728.0),
    ];
    let mut message = button_entries.to_vec();
    message.extend_from_slice(&[
        ("NoIcon", 0.0),
        ("Information", 1.0),
        ("Warning", 2.0),
        ("Critical", 3.0),
        ("Question", 4.0),
        ("Accepted", 1.0),
        ("Rejected", 0.0),
    ]);
    install_enum(engine, "MessageDialog", &message);
}

fn num(value: Option<&QmlValue>, default: f64) -> f64 {
    match value {
        Some(QmlValue::Number(n)) if n.is_finite() => *n,
        Some(QmlValue::Bool(b)) => if *b { 1.0 } else { 0.0 },
        Some(QmlValue::String(s)) => s.trim().parse().unwrap_or(default),
        _ => default,
    }
}

fn string(value: Option<&QmlValue>) -> String {
    value.map(QmlValue::to_js_string).unwrap_or_default()
}

fn get_bool(engine: &Engine, object: ObjectId, name: &str, default: bool) -> bool {
    engine
        .get_property(object, name)
        .ok()
        .map(|v| match v {
            QmlValue::Bool(b) => b,
            QmlValue::Number(n) => n != 0.0,
            QmlValue::String(s) => !s.is_empty() && s != "false" && s != "0",
            _ => default,
        })
        .unwrap_or(default)
}

fn set_if_changed(engine: &mut Engine, object: ObjectId, name: &str, value: QmlValue) {
    let current = engine.get_property(object, name).ok();
    if current.as_ref() != Some(&value) {
        let _ = engine.set_property(object, name, value);
    }
}

fn emit(engine: &mut Engine, object: ObjectId, signal: &str, args: Vec<QmlValue>) {
    let _ = engine.emit_signal_now(object, signal, args);
}

fn dialog_set_open(engine: &mut Engine, object: ObjectId, open: bool) {
    set_if_changed(engine, object, "visible", QmlValue::Bool(open));
    set_if_changed(engine, object, "open", QmlValue::Bool(open));
}

fn apply_backend(engine: &mut Engine, object: ObjectId, kind: &str, shared: &SharedState) -> bool {
    let mut auto_accept = false;
    match kind {
        "FileDialog" => {
            let files = shared.borrow_mut().dialogs.files.pop_front();
            if let Some(files) = files {
                let values: Vec<QmlValue> = files.iter().map(|f| QmlValue::String(f.clone())).collect();
                let first = files.first().cloned().unwrap_or_default();
                set_if_changed(engine, object, "selectedFiles", QmlValue::Array(values));
                set_if_changed(engine, object, "selectedFile", QmlValue::String(first.clone()));
                set_if_changed(engine, object, "currentFile", QmlValue::String(first));
                if let Some(parent) = files.first().and_then(|p| p.rsplit_once('/')).map(|(dir, _)| dir.to_string()) {
                    if !parent.is_empty() {
                        set_if_changed(engine, object, "currentFolder", QmlValue::String(parent));
                    }
                }
            }
            auto_accept = shared.borrow().dialogs.auto_accept;
        }
        "FolderDialog" => {
            let folder = shared.borrow_mut().dialogs.folders.pop_front();
            if let Some(folder) = folder {
                set_if_changed(engine, object, "selectedFolder", QmlValue::String(folder.clone()));
                set_if_changed(engine, object, "currentFolder", QmlValue::String(folder));
            }
            auto_accept = shared.borrow().dialogs.auto_accept;
        }
        "ColorDialog" => {
            let color = shared.borrow_mut().dialogs.colors.pop_front();
            if let Some(color) = color {
                set_if_changed(engine, object, "selectedColor", QmlValue::String(color.clone()));
                set_if_changed(engine, object, "currentColor", QmlValue::String(color));
            }
            auto_accept = shared.borrow().dialogs.auto_accept;
        }
        "FontDialog" => {
            let font = shared.borrow_mut().dialogs.fonts.pop_front();
            if let Some(font) = font {
                let value = font.to_qml();
                set_if_changed(engine, object, "selectedFont", value.clone());
                set_if_changed(engine, object, "currentFont", value);
            }
            auto_accept = shared.borrow().dialogs.auto_accept;
        }
        "MessageDialog" => {
            let button = shared.borrow_mut().dialogs.message_buttons.pop_front();
            if let Some(button) = button {
                set_if_changed(engine, object, "result", QmlValue::Number(button as f64));
            }
            auto_accept = shared.borrow().dialogs.auto_accept;
        }
        _ => {}
    }
    auto_accept
}

fn dialog_accept(engine: &mut Engine, object: ObjectId, kind: &str) {
    match kind {
        "FileDialog" => {
            let files = match engine.get_property(object, "selectedFiles") {
                Ok(QmlValue::Array(values)) if !values.is_empty() => {
                    values.iter().map(|v| v.to_js_string()).collect::<Vec<_>>()
                }
                _ => {
                    let file = engine
                        .get_property(object, "selectedFile")
                        .ok()
                        .map(|v| v.to_js_string())
                        .unwrap_or_default();
                    if file.is_empty() { Vec::new() } else { vec![file] }
                }
            };
            if !files.is_empty() {
                set_if_changed(engine, object, "selectedFile", QmlValue::String(files[0].clone()));
                let arr: Vec<QmlValue> = files.iter().map(|f| QmlValue::String(f.clone())).collect();
                set_if_changed(engine, object, "selectedFiles", QmlValue::Array(arr));
                emit(engine, object, "fileSelected", vec![QmlValue::String(files[0].clone())]);
                emit(
                    engine,
                    object,
                    "filesSelected",
                    vec![QmlValue::Array(files.iter().map(|f| QmlValue::String(f.clone())).collect())],
                );
            }
        }
        "FolderDialog" => {
            let folder = engine
                .get_property(object, "selectedFolder")
                .ok()
                .map(|v| v.to_js_string())
                .unwrap_or_default();
            if !folder.is_empty() {
                emit(engine, object, "folderSelected", vec![QmlValue::String(folder)]);
            }
        }
        "ColorDialog" => {
            let color = engine
                .get_property(object, "selectedColor")
                .ok()
                .map(|v| v.to_js_string())
                .unwrap_or_default();
            emit(engine, object, "colorSelected", vec![QmlValue::String(color)]);
        }
        "FontDialog" => {
            let font = engine
                .get_property(object, "selectedFont")
                .ok()
                .unwrap_or(QmlValue::Map(BTreeMap::new()));
            emit(engine, object, "fontSelected", vec![font]);
        }
        "MessageDialog" => {
            let result = engine
                .get_property(object, "result")
                .ok()
                .map(|v| num(Some(&v), 0.0))
                .unwrap_or(0.0);
            emit(engine, object, "buttonClicked", vec![QmlValue::Number(result)]);
        }
        _ => {}
    }
    emit(engine, object, "accepted", Vec::new());
    dialog_set_open(engine, object, false);
}

fn dialog_close_guarded(
    engine: &mut Engine,
    object: ObjectId,
    guard: &Rc<RefCell<bool>>,
    last: &Rc<RefCell<bool>>,
) {
    if *guard.borrow() {
        return;
    }
    let was = *last.borrow()
        || get_bool(engine, object, "open", false)
        || get_bool(engine, object, "visible", false);
    *guard.borrow_mut() = true;
    set_if_changed(engine, object, "open", QmlValue::Bool(false));
    set_if_changed(engine, object, "visible", QmlValue::Bool(false));
    *last.borrow_mut() = false;
    *guard.borrow_mut() = false;
    if was {
        emit(engine, object, "closed", Vec::new());
    }
}

fn dialog_reject_guarded(
    engine: &mut Engine,
    object: ObjectId,
    guard: &Rc<RefCell<bool>>,
    last: &Rc<RefCell<bool>>,
) {
    emit(engine, object, "rejected", Vec::new());
    dialog_close_guarded(engine, object, guard, last);
}

fn install_dialog_object_hooks(engine: &mut Engine, type_name: &'static str, shared: SharedState) {
    engine.register_native_factory(type_name, move |engine, object| {
        let shared = shared.clone();
        let guard = Rc::new(RefCell::new(false));
        let last_open = Rc::new(RefCell::new(false));
        for prop in ["open", "visible"] {
            let guard = guard.clone();
            let last_open = last_open.clone();
            let shared = shared.clone();
            engine.register_native_property_listener(object, prop, move |engine, object, prop_name, value| {
                if *guard.borrow() {
                    return;
                }
                let open = value.is_truthy();
                let was = *last_open.borrow();
                if open {
                    if !was {
                        let auto = apply_backend(engine, object, type_name, &shared);
                        *guard.borrow_mut() = true;
                        let other = if prop_name == "open" { "visible" } else { "open" };
                        set_if_changed(engine, object, other, QmlValue::Bool(true));
                        *last_open.borrow_mut() = true;
                        *guard.borrow_mut() = false;
                        emit(engine, object, "opened", Vec::new());
                        if auto {
                            dialog_accept(engine, object, type_name);
                        }
                    } else {
                        *guard.borrow_mut() = true;
                        let other = if prop_name == "open" { "visible" } else { "open" };
                        set_if_changed(engine, object, other, QmlValue::Bool(true));
                        *guard.borrow_mut() = false;
                    }
                } else if was {
                    *guard.borrow_mut() = true;
                    let other = if prop_name == "open" { "visible" } else { "open" };
                    set_if_changed(engine, object, other, QmlValue::Bool(false));
                    *last_open.borrow_mut() = false;
                    *guard.borrow_mut() = false;
                    emit(engine, object, "closed", Vec::new());
                }
            });
        }
        {
            let guard = guard.clone();
            let last_open = last_open.clone();
            let shared = shared.clone();
            engine.register_native_method(object, "open", move |engine, object, _args| {
                if get_bool(engine, object, "open", false) || get_bool(engine, object, "visible", false) {
                    return Ok(QmlValue::Undefined);
                }
                let auto = apply_backend(engine, object, type_name, &shared);
                *guard.borrow_mut() = true;
                set_if_changed(engine, object, "open", QmlValue::Bool(true));
                set_if_changed(engine, object, "visible", QmlValue::Bool(true));
                *last_open.borrow_mut() = true;
                *guard.borrow_mut() = false;
                emit(engine, object, "opened", Vec::new());
                if auto {
                    dialog_accept(engine, object, type_name);
                }
                Ok(QmlValue::Undefined)
            });
        }
        {
            let guard = guard.clone();
            let last_open = last_open.clone();
            engine.register_native_method(object, "close", move |engine, object, _args| {
                dialog_close_guarded(engine, object, &guard, &last_open);
                Ok(QmlValue::Undefined)
            });
        }
        {
            // `accept()` closes the dialog; no guard capture is needed since
            // dialog_accept calls dialog_set_open directly and the property
            // listener will not fire a duplicate open transition.
        }
        engine.register_native_method(object, "accept", move |engine, object, _args| {
            dialog_accept(engine, object, type_name);
            Ok(QmlValue::Undefined)
        });
        {
            let guard = guard.clone();
            let last_open = last_open.clone();
            engine.register_native_method(object, "reject", move |engine, object, _args| {
                dialog_reject_guarded(engine, object, &guard, &last_open);
                Ok(QmlValue::Undefined)
            });
        }
        if type_name == "FileDialog" {
            engine.register_native_method(object, "setSelectedFile", |engine, object, args| {
                let file = args.first().map(|v| string(Some(v))).unwrap_or_default();
                set_if_changed(engine, object, "selectedFile", QmlValue::String(file.clone()));
                let arr = if file.is_empty() {
                    Vec::new()
                } else {
                    vec![QmlValue::String(file)]
                };
                set_if_changed(engine, object, "selectedFiles", QmlValue::Array(arr));
                Ok(QmlValue::Undefined)
            });
        }
        if type_name == "MessageDialog" {
            engine.register_native_method(object, "clickButton", move |engine, object, args| {
                let button = args.first().map(|v| num(Some(v), 0.0)).unwrap_or(0.0);
                set_if_changed(engine, object, "result", QmlValue::Number(button));
                emit(engine, object, "buttonClicked", vec![QmlValue::Number(button)]);
                let b = button.round() as i64;
                let rejected = matches!(
                    b,
                    0x00010000 | 0x00020000 | 0x00040000 | 0x00200000 | 0x00400000 | 0x00800000
                );
                if b == 0x01000000 {
                    emit(engine, object, "helpRequested", Vec::new());
                } else if rejected {
                    emit(engine, object, "rejected", Vec::new());
                } else {
                    emit(engine, object, "accepted", Vec::new());
                }
                dialog_set_open(engine, object, false);
                Ok(QmlValue::Undefined)
            });
            engine.register_native_method(object, "done", move |engine, object, args| {
                let result = args.first().map(|v| num(Some(v), 0.0)).unwrap_or(0.0);
                set_if_changed(engine, object, "result", QmlValue::Number(result));
                if (result - 1.0).abs() < 0.5 {
                    emit(engine, object, "accepted", Vec::new());
                } else if result.abs() < 0.5 {
                    emit(engine, object, "rejected", Vec::new());
                }
                dialog_set_open(engine, object, false);
                Ok(QmlValue::Undefined)
            });
        }
    });
}

pub(crate) fn install_dialogs(engine: &mut Engine, shared: SharedState) {
    install_dialog_types(engine);
    for type_name in [
        "FileDialog",
        "FolderDialog",
        "ColorDialog",
        "MessageDialog",
        "FontDialog",
    ] {
        install_dialog_object_hooks(engine, type_name, shared.clone());
    }
}
