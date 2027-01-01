//! Headless `Quickshell.Io` runtime: safe FileView/JsonAdapter, dry-run
//! Process with collectors/parsers, and the pure `RawLevelSource` model.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use kani_shell::io::fileview::{FileError, FileSystem};
use qml_runtime::{Engine, ObjectId, QmlValue};
use qml_syntax::PropertyKind;

use crate::state::SharedState;
use crate::types::{add_prop, mutate_type, with_props};

pub fn install_io_types(engine: &mut Engine) {
    mutate_type(engine, "FileView", |meta| {
        for (name, kind, default, readonly) in [
            ("path", PropertyKind::String, QmlValue::String(String::new()), false),
            ("text", PropertyKind::String, QmlValue::String(String::new()), true),
            ("data", PropertyKind::String, QmlValue::String(String::new()), true),
            ("loaded", PropertyKind::Bool, QmlValue::Bool(false), true),
            ("preload", PropertyKind::Bool, QmlValue::Bool(true), false),
            ("watchChanges", PropertyKind::Bool, QmlValue::Bool(false), false),
            ("blockWrites", PropertyKind::Bool, QmlValue::Bool(false), false),
            ("atomicWrites", PropertyKind::Bool, QmlValue::Bool(false), false),
            ("blockLoading", PropertyKind::Bool, QmlValue::Bool(false), false),
            ("blockAllReads", PropertyKind::Bool, QmlValue::Bool(false), false),
            ("printErrors", PropertyKind::Bool, QmlValue::Bool(false), false),
            ("adapter", PropertyKind::Var, QmlValue::Undefined, false),
        ] {
            add_prop(meta, name, kind, default, readonly);
        }
        for method in [
            "reload",
            "text",
            "data",
            "setText",
            "setData",
            "writeAdapter",
            "waitForJob",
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
    with_props(
        engine,
        "JsonAdapter",
        &[
            ("objectName", PropertyKind::String, QmlValue::String(String::new())),
            ("pretty", PropertyKind::Bool, QmlValue::Bool(false)),
        ],
    );
    mutate_type(engine, "Process", |meta| {
        for (name, kind, default, readonly) in [
            ("command", PropertyKind::List, QmlValue::Array(Vec::new()), false),
            ("running", PropertyKind::Bool, QmlValue::Bool(false), false),
            ("workingDirectory", PropertyKind::String, QmlValue::String(String::new()), false),
            ("environment", PropertyKind::Var, QmlValue::Undefined, false),
            ("clearEnvironment", PropertyKind::Bool, QmlValue::Bool(false), false),
            ("stdinEnabled", PropertyKind::Bool, QmlValue::Bool(false), false),
            ("stdout", PropertyKind::Var, QmlValue::Undefined, false),
            ("stderr", PropertyKind::Var, QmlValue::Undefined, false),
            ("processId", PropertyKind::Var, QmlValue::Undefined, true),
        ] {
            add_prop(meta, name, kind, default, readonly);
        }
        for signal in [("started", vec![]), ("exited", vec!["exitCode".into(), "exitStatus".into()])] {
            if !meta.signals.iter().any(|s| s.name == signal.0) {
                meta.signals.push(qml_runtime::SignalMeta {
                    name: signal.0.into(),
                    params: signal.1,
                });
            }
        }
        for method in ["kill", "terminate", "closeStdin"] {
            if !meta.methods.iter().any(|m| m.name == method) {
                meta.methods.push(qml_runtime::MethodMeta {
                    name: method.into(),
                    params: vec![],
                    description: String::new(),
                });
            }
        }
    });
    with_props(
        engine,
        "StdioCollector",
        &[
            ("text", PropertyKind::String, QmlValue::String(String::new())),
            ("data", PropertyKind::String, QmlValue::String(String::new())),
            ("waitForEnd", PropertyKind::Bool, QmlValue::Bool(false)),
        ],
    );
    mutate_type(engine, "StdioCollector", |meta| {
        if !meta.signals.iter().any(|s| s.name == "streamFinished") {
            meta.signals.push(qml_runtime::SignalMeta {
                name: "streamFinished".into(),
                params: vec![],
            });
        }
    });
    with_props(
        engine,
        "SplitParser",
        &[
            ("splitMarker", PropertyKind::String, QmlValue::String("\n".into())),
            ("data", PropertyKind::String, QmlValue::String(String::new())),
        ],
    );
    mutate_type(engine, "SplitParser", |meta| {
        if !meta.signals.iter().any(|s| s.name == "read") {
            meta.signals.push(qml_runtime::SignalMeta {
                name: "read".into(),
                params: vec!["line".into()],
            });
        }
    });
    mutate_type(engine, "DataStream", |meta| {
        add_prop(meta, "parser", PropertyKind::Var, QmlValue::Undefined, false);
        add_prop(
            meta,
            "data",
            PropertyKind::String,
            QmlValue::String(String::new()),
            true,
        );
        if !meta.signals.iter().any(|s| s.name == "read") {
            meta.signals.push(qml_runtime::SignalMeta {
                name: "read".into(),
                params: vec!["line".into()],
            });
        }
    });
    mutate_type(engine, "DataStreamParser", |meta| {
        add_prop(
            meta,
            "data",
            PropertyKind::String,
            QmlValue::String(String::new()),
            true,
        );
        if !meta.signals.iter().any(|s| s.name == "read") {
            meta.signals.push(qml_runtime::SignalMeta {
                name: "read".into(),
                params: vec!["line".into()],
            });
        }
    });
    mutate_type(engine, "RawLevelSource", |meta| {
        for (name, kind, default, readonly) in [
            ("running", PropertyKind::Bool, QmlValue::Bool(false), false),
            ("command", PropertyKind::String, QmlValue::String("cava".into()), false),
            ("bands", PropertyKind::Int, QmlValue::Number(128.0), false),
            ("framerate", PropertyKind::Int, QmlValue::Number(30.0), false),
            ("levels", PropertyKind::List, QmlValue::Array(Vec::new()), true),
            ("peak", PropertyKind::Real, QmlValue::Number(0.0), true),
            ("frameCount", PropertyKind::Int, QmlValue::Number(0.0), true),
            ("errorString", PropertyKind::String, QmlValue::String(String::new()), true),
        ] {
            add_prop(meta, name, kind, default, readonly);
        }
    });
}

struct RuntimeFs {
    shared: SharedState,
}

impl FileSystem for RuntimeFs {
    fn read(&mut self, path: &str) -> Result<Vec<u8>, FileError> {
        let state = self.shared.borrow();
        if let Some(data) = state.files.get(path) {
            return Ok(data.clone());
        }
        if state.config.allow_real_reads {
            return std::fs::read(path).map_err(|err| match err.kind() {
                std::io::ErrorKind::NotFound => FileError::FileNotFound,
                std::io::ErrorKind::PermissionDenied => FileError::PermissionDenied,
                _ => FileError::Unknown,
            });
        }
        Err(FileError::FileNotFound)
    }

    fn write(&mut self, path: &str, data: &[u8]) -> Result<(), FileError> {
        let mut state = self.shared.borrow_mut();
        if state.files.contains_key(path) {
            state.files.insert(path.to_string(), data.to_vec());
            return Ok(());
        }
        let target = Path::new(path);
        let allowed = state
            .config
            .write_roots
            .iter()
            .any(|root| target.starts_with(root));
        if allowed {
            drop(state);
            return atomic_write(Path::new(path), data);
        }
        Err(FileError::PermissionDenied)
    }

    fn modified(&mut self, path: &str) -> Result<u64, FileError> {
        {
            let state = self.shared.borrow();
            if state.files.contains_key(path) {
                // Virtual files have a synthetic stamp derived from length.
                return Ok(state.files.get(path).map(|b| b.len() as u64).unwrap_or(0));
            }
        }
        let state = self.shared.borrow();
        if !state.config.allow_real_reads {
            return Err(FileError::FileNotFound);
        }
        let meta = std::fs::metadata(path).map_err(|err| match err.kind() {
            std::io::ErrorKind::NotFound => FileError::FileNotFound,
            std::io::ErrorKind::PermissionDenied => FileError::PermissionDenied,
            _ => FileError::Unknown,
        })?;
        if !meta.is_file() {
            return Err(FileError::NotAFile);
        }
        Ok(meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0))
    }
}

fn map_fs_error(err: &std::io::Error) -> FileError {
    match err.kind() {
        std::io::ErrorKind::PermissionDenied => FileError::PermissionDenied,
        std::io::ErrorKind::NotFound => FileError::FileNotFound,
        _ => FileError::Unknown,
    }
}

/// Writes through a unique temporary file in the target directory and renames
/// it into place, so readers never observe a partially written file and no
/// temporary files remain on success or failure.
fn atomic_write(path: &Path, data: &[u8]) -> Result<(), FileError> {
    use std::io::Write;

    static NEXT_TEMP: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let parent = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let file_name = path.file_name().ok_or(FileError::Unknown)?;
    let file_name = file_name.to_string_lossy();
    let mut temp_path = None;
    let mut file = None;
    for _ in 0..16 {
        let id = NEXT_TEMP.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let candidate = parent.join(format!(
            ".{}.kani-tmp-{}-{}",
            file_name,
            std::process::id(),
            id
        ));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(opened) => {
                temp_path = Some(candidate);
                file = Some(opened);
                break;
            }
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(map_fs_error(&err)),
        }
    }
    let (Some(temp_path), Some(mut file)) = (temp_path, file) else {
        return Err(FileError::Unknown);
    };
    let write_result = file
        .write_all(data)
        .and_then(|_| file.flush())
        .map_err(|err| map_fs_error(&err));
    drop(file);
    if let Err(err) = write_result {
        let _ = std::fs::remove_file(&temp_path);
        return Err(err);
    }
    if let Err(err) = std::fs::rename(&temp_path, path) {
        let _ = std::fs::remove_file(&temp_path);
        return Err(map_fs_error(&err));
    }
    Ok(())
}

struct FileNative {
    model: kani_shell::io::FileView,
    block_all_reads: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct WatchStamp {
    len: u64,
    modified_ns: u128,
    hash: u64,
}

fn watch_stamp(path: &str) -> Option<WatchStamp> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let len = meta.len();
    let modified_ns = meta
        .modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let hash = if len <= 4 * 1024 * 1024 {
        std::fs::read(path)
            .ok()
            .map(|bytes| {
                let mut hash: u64 = 0xcbf29ce484222325;
                for byte in bytes {
                    hash ^= u64::from(byte);
                    hash = hash.wrapping_mul(0x100000001b3);
                }
                hash
            })
            .unwrap_or(0)
    } else {
        0
    };
    Some(WatchStamp {
        len,
        modified_ns,
        hash,
    })
}

#[derive(Debug, Clone)]
struct WatchEntry {
    path: String,
    active: bool,
    generation: u64,
    baseline: Option<WatchStamp>,
}

#[derive(Default)]
struct WatchState {
    shutdown: bool,
    entries: HashMap<u64, WatchEntry>,
    dirty: HashSet<u64>,
}

/// One shared polling thread per runtime detects real filesystem changes for
/// every watching `FileView`. It only touches filesystem metadata/bytes and
/// marks paths dirty; the QML engine and signals stay on the runtime thread.
struct FileWatchHub {
    state: Arc<Mutex<WatchState>>,
    thread: Option<JoinHandle<()>>,
}

impl FileWatchHub {
    fn new() -> Self {
        let state = Arc::new(Mutex::new(WatchState::default()));
        let worker = state.clone();
        let thread = std::thread::Builder::new()
            .name("Kani-filewatch".into())
            .spawn(move || loop {
                let snapshot: Vec<(u64, WatchEntry)> = {
                    let Ok(guard) = worker.lock() else {
                        break;
                    };
                    if guard.shutdown {
                        break;
                    }
                    guard
                        .entries
                        .iter()
                        .map(|(key, entry)| (*key, entry.clone()))
                        .collect()
                };
                for (key, entry) in snapshot {
                    if !entry.active || entry.path.is_empty() {
                        continue;
                    }
                    let stamp = watch_stamp(&entry.path);
                    if stamp != entry.baseline {
                        if let Ok(mut guard) = worker.lock() {
                            if guard.shutdown {
                                return;
                            }
                            if let Some(current) = guard.entries.get_mut(&key) {
                                if current.active
                                    && current.path == entry.path
                                    && current.generation == entry.generation
                                {
                                    current.baseline = stamp;
                                    guard.dirty.insert(key);
                                }
                            }
                        }
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            })
            .ok();
        Self { state, thread }
    }

    fn update(&self, object: ObjectId, path: &str, active: bool) {
        let key = object.0 as u64;
        let Ok(mut guard) = self.state.lock() else {
            return;
        };
        if !active || path.is_empty() {
            if let Some(entry) = guard.entries.get_mut(&key) {
                entry.active = false;
                entry.generation = entry.generation.wrapping_add(1);
            }
            guard.dirty.remove(&key);
            return;
        }
        match guard.entries.get_mut(&key) {
            Some(entry) if entry.path == path => {
                if !entry.active {
                    entry.active = true;
                    entry.generation = entry.generation.wrapping_add(1);
                }
            }
            _ => {
                let entry = guard.entries.entry(key).or_insert(WatchEntry {
                    path: String::new(),
                    active: false,
                    generation: 0,
                    baseline: None,
                });
                entry.generation = entry.generation.wrapping_add(1);
                entry.path = path.to_string();
                entry.active = true;
                entry.baseline = watch_stamp(path);
                guard.dirty.remove(&key);
            }
        }
    }

    fn remove(&self, object: ObjectId) {
        let key = object.0 as u64;
        if let Ok(mut guard) = self.state.lock() {
            guard.entries.remove(&key);
            guard.dirty.remove(&key);
        }
    }

    fn take_dirty(&self) -> Vec<u64> {
        let Ok(mut guard) = self.state.lock() else {
            return Vec::new();
        };
        let dirty: Vec<u64> = guard.dirty.drain().collect();
        dirty
    }
}

impl Drop for FileWatchHub {
    fn drop(&mut self) {
        if let Ok(mut guard) = self.state.lock() {
            guard.shutdown = true;
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn json_to_qml(value: &serde_json::Value) -> QmlValue {
    match value {
        serde_json::Value::Null => QmlValue::Null,
        serde_json::Value::Bool(value) => QmlValue::Bool(*value),
        serde_json::Value::Number(number) => {
            QmlValue::Number(number.as_f64().unwrap_or(0.0))
        }
        serde_json::Value::String(text) => QmlValue::String(text.clone()),
        serde_json::Value::Array(items) => {
            QmlValue::Array(items.iter().map(json_to_qml).collect())
        }
        serde_json::Value::Object(map) => {
            let mut out = BTreeMap::new();
            for (key, value) in map {
                out.insert(key.clone(), json_to_qml(value));
            }
            QmlValue::Map(out)
        }
    }
}

fn qml_to_json(value: &QmlValue) -> serde_json::Value {
    match value {
        QmlValue::Undefined | QmlValue::Null => serde_json::Value::Null,
        QmlValue::Bool(value) => serde_json::Value::Bool(*value),
        QmlValue::Number(value) => serde_json::Number::from_f64(*value)
            .map(serde_json::Value::Number)
            .unwrap_or(serde_json::Value::Null),
        QmlValue::String(text) => serde_json::Value::String(text.clone()),
        QmlValue::Array(items) => {
            serde_json::Value::Array(items.iter().map(qml_to_json).collect())
        }
        QmlValue::Map(map) => {
            let mut out = serde_json::Map::new();
            for (key, value) in map {
                out.insert(key.clone(), qml_to_json(value));
            }
            serde_json::Value::Object(out)
        }
        QmlValue::Object(_) | QmlValue::Function(_) => serde_json::Value::Null,
    }
}

fn json_adapter_child(engine: &Engine, object: ObjectId) -> Option<ObjectId> {
    engine
        .children(object)
        .iter()
        .copied()
        .find(|child| engine.type_name(*child) == Some("JsonAdapter"))
}

fn sync_json_adapter(engine: &mut Engine, object: ObjectId, text: &str) {
    let Some(adapter) = json_adapter_child(engine, object) else {
        return;
    };
    // QML shells commonly give the child `JsonAdapter { id: adapter }` and
    // access it unqualified from FileView signal handlers. Expose the child
    // through FileView's `adapter` property before emitting `loaded`.
    let _ = engine.set_property(object, "adapter", QmlValue::Object(adapter));
    if !text.is_empty() {
        if let Ok(serde_json::Value::Object(map)) = serde_json::from_str::<serde_json::Value>(text) {
            for (key, value) in map {
                let _ = engine.set_property(adapter, &key, json_to_qml(&value));
            }
        }
    }
    let _ = engine.emit_signal(adapter, "adapterUpdated", vec![]);
    let _ = engine.emit_signal(object, "adapterUpdated", vec![]);
}

fn serialize_json_adapter(engine: &Engine, object: ObjectId) -> Option<String> {
    let adapter = json_adapter_child(engine, object)?;
    let obj = engine.object(adapter)?;
    let mut map = serde_json::Map::new();
    for property in &obj.properties {
        if property.name == "objectName" || property.name == "pretty" {
            continue;
        }
        map.insert(property.name.clone(), qml_to_json(&property.value));
    }
    serde_json::to_string(&serde_json::Value::Object(map)).ok()
}

#[derive(Clone)]
struct FileSnapshot {
    text: String,
    data: String,
    loaded: bool,
    error: Option<FileError>,
}

fn file_snapshot(native: &FileNative) -> FileSnapshot {
    FileSnapshot {
        text: native.model.text().to_string(),
        data: String::from_utf8_lossy(native.model.data()).into_owned(),
        loaded: native.model.loaded(),
        error: native.model.last_error(),
    }
}

fn apply_file_snapshot(engine: &mut Engine, object: ObjectId, snapshot: &FileSnapshot) {
    let _ = engine.set_property(object, "text", QmlValue::String(snapshot.text.clone()));
    let _ = engine.set_property(object, "data", QmlValue::String(snapshot.data.clone()));
    let _ = engine.set_property(object, "loaded", QmlValue::Bool(snapshot.loaded));
    if let Some(code) = snapshot.error {
        let _ = engine.set_property(
            object,
            "error",
            QmlValue::Number(code.as_usize() as f64),
        );
    }
}

#[derive(Default)]
struct FileEventSummary {
    saved: bool,
    save_failed: bool,
}

fn emit_file_events(
    engine: &mut Engine,
    object: ObjectId,
    events: Vec<kani_shell::io::FileEvent>,
    text: &str,
) -> FileEventSummary {
    let mut summary = FileEventSummary::default();
    for event in events {
        match event {
            kani_shell::io::FileEvent::Loaded => {
                sync_json_adapter(engine, object, text);
                let _ = engine.emit_signal(object, "loaded", vec![]);
            }
            kani_shell::io::FileEvent::LoadFailed(err) => {
                let _ = engine.set_property(object, "loaded", QmlValue::Bool(false));
                let _ = engine.set_property(
                    object,
                    "error",
                    QmlValue::Number(err.as_usize() as f64),
                );
                let _ = engine.emit_signal(
                    object,
                    "loadFailed",
                    vec![QmlValue::Number(err.as_usize() as f64)],
                );
            }
            kani_shell::io::FileEvent::Saved => {
                summary.saved = true;
                let _ = engine.emit_signal(object, "saved", vec![]);
            }
            kani_shell::io::FileEvent::SaveFailed(err) => {
                summary.save_failed = true;
                let _ = engine.set_property(
                    object,
                    "error",
                    QmlValue::Number(err.as_usize() as f64),
                );
                let _ = engine.emit_signal(
                    object,
                    "saveFailed",
                    vec![QmlValue::Number(err.as_usize() as f64)],
                );
            }
            kani_shell::io::FileEvent::FileChanged => {
                sync_json_adapter(engine, object, text);
                let _ = engine.emit_signal(object, "fileChanged", vec![]);
            }
        }
    }
    summary
}

fn sync_file_model_from_props(engine: &Engine, object: ObjectId, native: &mut FileNative) {
    if let Ok(QmlValue::String(path)) = engine.get_property(object, "path") {
        // Avoid an implicit reload inside FileView::set_path while syncing;
        // the explicit preload listener below performs it once with events.
        let preload = native.model.preload();
        native.model.set_preload(false);
        native.model.set_path(path);
        native.model.set_preload(preload);
    }
    if let Ok(value) = engine.get_property(object, "preload") {
        native.model.set_preload(value.is_truthy());
    }
    if let Ok(value) = engine.get_property(object, "watchChanges") {
        native.model.set_watch_changes(value.is_truthy());
    }
    if let Ok(value) = engine.get_property(object, "blockWrites") {
        native.model.set_block_writes(value.is_truthy());
    }
    if let Ok(value) = engine.get_property(object, "atomicWrites") {
        native.model.set_atomic_writes(value.is_truthy());
    }
}

fn file_reload(
    engine: &mut Engine,
    object: ObjectId,
    native: &Rc<RefCell<FileNative>>,
    explicit: bool,
) -> bool {
    let (path, block_all) = {
        let mut state = native.borrow_mut();
        sync_file_model_from_props(engine, object, &mut state);
        state.block_all_reads = engine
            .get_property(object, "blockAllReads")
            .map(|v| v.is_truthy())
            .unwrap_or(false);
        (state.model.path().to_string(), state.block_all_reads)
    };
    if block_all && !explicit {
        return false;
    }
    if path.is_empty() {
        let _ = engine.emit_signal(
            object,
            "loadFailed",
            vec![QmlValue::Number(FileError::FileNotFound.as_usize() as f64)],
        );
        return false;
    }
    let now = engine.clock_ms() as u64;
    let (result, events, snapshot) = {
        let mut state = native.borrow_mut();
        let result = state.model.reload(now);
        let events = state.model.drain_events();
        let snapshot = file_snapshot(&state);
        (result, events, snapshot)
    };
    if result.is_ok() {
        apply_file_snapshot(engine, object, &snapshot);
    } else {
        let _ = engine.set_property(object, "loaded", QmlValue::Bool(false));
    }
    emit_file_events(engine, object, events, &snapshot.text);
    result.is_ok()
}

fn file_poll(engine: &mut Engine, object: ObjectId, native: &Rc<RefCell<FileNative>>) -> bool {
    if engine.object(object).is_none() {
        return false;
    }
    let now = engine.clock_ms() as u64;
    let (changed, events, snapshot) = {
        let Ok(mut state) = native.try_borrow_mut() else {
            return false;
        };
        sync_file_model_from_props(engine, object, &mut state);
        state.block_all_reads = engine
            .get_property(object, "blockAllReads")
            .map(|v| v.is_truthy())
            .unwrap_or(false);
        if state.block_all_reads
            || !state.model.watch_changes()
            || !state.model.loaded()
            || state.model.path().is_empty()
        {
            return false;
        }
        let changed = state.model.poll(now);
        let events = state.model.drain_events();
        let snapshot = file_snapshot(&state);
        (changed, events, snapshot)
    };
    if !changed && events.is_empty() {
        return false;
    }
    apply_file_snapshot(engine, object, &snapshot);
    emit_file_events(engine, object, events, &snapshot.text);
    changed
}

fn file_background_poll(
    engine: &mut Engine,
    object: ObjectId,
    native: &Rc<RefCell<FileNative>>,
) -> bool {
    if engine.object(object).is_none() {
        return false;
    }
    let now = engine.clock_ms() as u64;
    let (changed, events, snapshot) = {
        let Ok(mut state) = native.try_borrow_mut() else {
            return false;
        };
        sync_file_model_from_props(engine, object, &mut state);
        state.block_all_reads = engine
            .get_property(object, "blockAllReads")
            .map(|v| v.is_truthy())
            .unwrap_or(false);
        if state.block_all_reads
            || !state.model.watch_changes()
            || !state.model.loaded()
            || state.model.path().is_empty()
        {
            return false;
        }
        let changed = state.model.poll_now(now);
        let events = state.model.drain_events();
        let snapshot = file_snapshot(&state);
        (changed, events, snapshot)
    };
    if !changed && events.is_empty() {
        return false;
    }
    apply_file_snapshot(engine, object, &snapshot);
    emit_file_events(engine, object, events, &snapshot.text);
    changed
}

fn run_file_write(
    engine: &mut Engine,
    object: ObjectId,
    native: &Rc<RefCell<FileNative>>,
    write: impl FnOnce(&mut kani_shell::io::FileView, u64) -> Result<(), FileError>,
) {
    let now = engine.clock_ms() as u64;
    let (result, events, snapshot) = {
        let mut state = native.borrow_mut();
        sync_file_model_from_props(engine, object, &mut state);
        let result = write(&mut state.model, now);
        let events = state.model.drain_events();
        let snapshot = file_snapshot(&state);
        (result, events, snapshot)
    };
    apply_file_snapshot(engine, object, &snapshot);
    let summary = emit_file_events(engine, object, events, &snapshot.text);
    if let Err(err) = result {
        if !summary.save_failed {
            let _ = engine.set_property(
                object,
                "error",
                QmlValue::Number(err.as_usize() as f64),
            );
            let _ = engine.emit_signal(
                object,
                "saveFailed",
                vec![QmlValue::Number(err.as_usize() as f64)],
            );
        }
    }
}

type FileViewRegistry = Rc<RefCell<Vec<(ObjectId, std::rc::Weak<RefCell<FileNative>>)>>>;

fn register_fileview_factory(
    engine: &mut Engine,
    shared: SharedState,
    registry: FileViewRegistry,
    watch_hub: Rc<FileWatchHub>,
) {
    engine.register_native_factory("FileView", move |engine, object| {
        let model = kani_shell::io::FileView::new()
            .with_fs(Box::new(RuntimeFs { shared: shared.clone() }));
        let native = Rc::new(RefCell::new(FileNative {
            model,
            block_all_reads: false,
        }));
        registry.borrow_mut().push((object, Rc::downgrade(&native)));
        {
            let native = native.clone();
            engine.register_native_method(object, "reload", move |engine, object, _args| {
                let _ = file_reload(engine, object, &native, true);
                Ok(QmlValue::Undefined)
            });
        }
        {
            let native = native.clone();
            engine.register_native_method(object, "text", move |engine, object, _args| {
                let loaded = engine
                    .get_property(object, "loaded")
                    .map(|value| value.is_truthy())
                    .unwrap_or(false);
                if !loaded {
                    let _ = file_reload(engine, object, &native, true);
                }
                let state = native.borrow();
                Ok(QmlValue::String(state.model.text().to_string()))
            });
        }
        {
            let native = native.clone();
            engine.register_native_method(object, "data", move |engine, object, _args| {
                let loaded = engine
                    .get_property(object, "loaded")
                    .map(|value| value.is_truthy())
                    .unwrap_or(false);
                if !loaded {
                    let _ = file_reload(engine, object, &native, true);
                }
                let state = native.borrow();
                Ok(QmlValue::String(
                    String::from_utf8_lossy(state.model.data()).into_owned(),
                ))
            });
        }
        {
            let native = native.clone();
            engine.register_native_method(object, "setText", move |engine, object, args| {
                let text = args.first().map(QmlValue::to_js_string).unwrap_or_default();
                run_file_write(engine, object, &native, |model, now| {
                    model.set_text(&text, now)
                });
                Ok(QmlValue::Undefined)
            });
        }
        {
            let native = native.clone();
            engine.register_native_method(object, "setData", move |engine, object, args| {
                let bytes = args.first().map(QmlValue::to_js_string).unwrap_or_default();
                run_file_write(engine, object, &native, |model, now| {
                    model.set_data(bytes.as_bytes(), now)
                });
                Ok(QmlValue::Undefined)
            });
        }
        {
            let native = native.clone();
            engine.register_native_method(object, "writeAdapter", move |engine, object, _args| {
                if let Some(text) = serialize_json_adapter(engine, object) {
                    run_file_write(engine, object, &native, |model, now| {
                        model.set_text(&text, now)
                    });
                }
                Ok(QmlValue::Undefined)
            });
        }
        engine.register_native_method(object, "waitForJob", |_engine, _object, _args| {
            Ok(QmlValue::Undefined)
        });
        for property in ["path", "preload", "watchChanges", "blockWrites", "atomicWrites", "blockAllReads", "blockLoading"] {
            let native = native.clone();
            let watch_hub = watch_hub.clone();
            engine.register_native_property_listener(object, property, move |engine, object, name, _value| {
                let (path, active, block_all) = {
                    let mut state = native.borrow_mut();
                    sync_file_model_from_props(engine, object, &mut state);
                    if name == "blockAllReads" {
                        state.block_all_reads = engine
                            .get_property(object, "blockAllReads")
                            .map(|v| v.is_truthy())
                            .unwrap_or(false);
                    }
                    let path = state.model.path().to_string();
                    let active = state.model.watch_changes()
                        && !state.block_all_reads
                        && !path.is_empty();
                    (path, active, state.block_all_reads)
                };
                watch_hub.update(object, &path, active);
                if name == "path" || name == "preload" {
                    let preload = engine
                        .get_property(object, "preload")
                        .map(|v| v.is_truthy())
                        .unwrap_or(false);
                    let block_loading = engine
                        .get_property(object, "blockLoading")
                        .map(|v| v.is_truthy())
                        .unwrap_or(false);
                    if preload && !block_loading && !path.is_empty() && !block_all {
                        let _ = file_reload(engine, object, &native, false);
                        let (path, active) = {
                            let state = native.borrow();
                            (
                                state.model.path().to_string(),
                                state.model.watch_changes()
                                    && !state.block_all_reads
                                    && !state.model.path().is_empty(),
                            )
                        };
                        watch_hub.update(object, &path, active);
                    }
                }
            });
        }
        {
            let registry = registry.clone();
            let watch_hub = watch_hub.clone();
            engine.register_native_destroy_hook(object, move |_engine, object| {
                watch_hub.remove(object);
                registry.borrow_mut().retain(|(id, _)| *id != object);
            });
        }
    });
}

struct ProcessNative {
    handling: bool,
    process: Option<kani_shell::io::Process>,
    stdout_bytes: Vec<u8>,
    stderr_bytes: Vec<u8>,
    stdout_parser: String,
    stderr_parser: String,
}

impl ProcessNative {
    fn new() -> Self {
        Self {
            handling: false,
            process: None,
            stdout_bytes: Vec::new(),
            stderr_bytes: Vec::new(),
            stdout_parser: String::new(),
            stderr_parser: String::new(),
        }
    }

    fn reset_output(&mut self) {
        self.stdout_bytes.clear();
        self.stderr_bytes.clear();
        self.stdout_parser.clear();
        self.stderr_parser.clear();
    }

    fn stop_process(&mut self) {
        if let Some(mut process) = self.process.take() {
            if process.running() {
                process.terminate();
            }
        }
        self.reset_output();
    }
}

type ProcessRegistry = Rc<RefCell<Vec<(ObjectId, std::rc::Weak<RefCell<ProcessNative>>)>>>;

fn read_command(engine: &Engine, object: ObjectId) -> Vec<String> {
    match engine.get_property(object, "command") {
        Ok(QmlValue::Array(items)) => items
            .iter()
            .map(QmlValue::to_js_string)
            .filter(|part| !part.is_empty())
            .collect(),
        Ok(QmlValue::String(text)) => text
            .split_whitespace()
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    }
}

fn read_environment(engine: &Engine, object: ObjectId) -> BTreeMap<String, String> {
    let mut environment = BTreeMap::new();
    match engine.get_property(object, "environment") {
        Ok(QmlValue::Map(map)) => {
            for (key, value) in map {
                if !matches!(value, QmlValue::Undefined | QmlValue::Null) {
                    environment.insert(key, value.to_js_string());
                }
            }
        }
        Ok(QmlValue::Array(items)) => {
            for item in items {
                match item {
                    QmlValue::String(text) => {
                        if let Some((key, value)) = text.split_once('=') {
                            if !key.is_empty() {
                                environment.insert(key.to_string(), value.to_string());
                            }
                        }
                    }
                    QmlValue::Array(pair) if pair.len() >= 2 => {
                        environment.insert(
                            pair[0].to_js_string(),
                            pair[1].to_js_string(),
                        );
                    }
                    QmlValue::Map(map) => {
                        for (key, value) in map {
                            environment.insert(key, value.to_js_string());
                        }
                    }
                    _ => {}
                }
            }
        }
        _ => {}
    }
    environment
}

fn build_process_config(
    engine: &Engine,
    object: ObjectId,
    command: Vec<String>,
) -> kani_shell::io::ProcessConfig {
    let mut config = kani_shell::io::ProcessConfig::default();
    config.command = command;
    if let Ok(QmlValue::String(dir)) = engine.get_property(object, "workingDirectory") {
        if !dir.is_empty() {
            config.working_directory = Some(dir);
        }
    }
    config.clear_environment = engine
        .get_property(object, "clearEnvironment")
        .map(|value| value.is_truthy())
        .unwrap_or(false);
    config.stdin_enabled = engine
        .get_property(object, "stdinEnabled")
        .map(|value| value.is_truthy())
        .unwrap_or(false);
    config.environment = read_environment(engine, object);
    config
}

fn spawn_detached_config(config: &kani_shell::io::ProcessConfig) -> Result<(), std::io::Error> {
    let Some(program) = config.command.first() else {
        return Ok(());
    };
    let mut command = std::process::Command::new(program);
    command.args(&config.command[1..]);
    if let Some(dir) = &config.working_directory {
        command.current_dir(dir);
    }
    if config.clear_environment {
        command.env_clear();
    }
    for (key, value) in &config.environment {
        command.env(key, value);
    }
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = command.spawn()?;
    // Reap the child in the background without blocking the caller, so
    // long-running detached helpers never accumulate zombies.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

pub(crate) fn spawn_detached_command(command: &[String]) -> Result<(), std::io::Error> {
    let config = kani_shell::io::ProcessConfig {
        command: command.to_vec(),
        ..kani_shell::io::ProcessConfig::default()
    };
    spawn_detached_config(&config)
}

fn process_allowed(shared: &SharedState, command: &[String]) -> bool {
    let state = shared.borrow();
    state.config.allow_real_processes
        || state
            .config
            .allowed_processes
            .iter()
            .any(|program| *program == command[0])
}

fn stream_target(engine: &Engine, object: ObjectId, prop: &str) -> Option<ObjectId> {
    let target = engine
        .get_property(object, prop)
        .ok()
        .and_then(|value| value.as_object())?;
    resolve_stream_parser(engine, target)
}

/// `DataStream { parser: SplitParser { ... } }` wraps a stream parser; forward
/// output to the nested parser while also keeping the wrapper's `data` in sync.
fn resolve_stream_parser(engine: &Engine, target: ObjectId) -> Option<ObjectId> {
    if engine.type_name(target) == Some("DataStream") {
        if let Some(parser) = engine
            .get_property(target, "parser")
            .ok()
            .and_then(|value| value.as_object())
        {
            return Some(parser);
        }
    }
    Some(target)
}

fn split_marker(engine: &Engine, target: ObjectId) -> String {
    match engine.get_property(target, "splitMarker") {
        Ok(QmlValue::String(marker)) if !marker.is_empty() => marker,
        _ => "\n".to_string(),
    }
}

fn deliver_process_output(
    engine: &mut Engine,
    object: ObjectId,
    stdout: &str,
    stderr: &str,
) {
    for (prop, output) in [("stdout", stdout), ("stderr", stderr)] {
        let target = stream_target(engine, object, prop);
        let Some(target) = target else {
            continue;
        };
        match engine.type_name(target) {
            Some("StdioCollector") => {
                let _ = engine.set_property(target, "text", QmlValue::String(output.to_string()));
                let _ = engine.set_property(target, "data", QmlValue::String(output.to_string()));
                let _ = engine.emit_signal(target, "streamFinished", vec![]);
            }
            Some("SplitParser") | Some("DataStreamParser") => {
                let _ = engine.set_property(target, "data", QmlValue::String(output.to_string()));
                let marker = split_marker(engine, target);
                if marker == "\n" {
                    for line in output.lines() {
                        let _ = engine.emit_signal(
                            target,
                            "read",
                            vec![QmlValue::String(line.to_string())],
                        );
                    }
                } else {
                    for line in output.split(&marker) {
                        if line.is_empty() {
                            continue;
                        }
                        let _ = engine.emit_signal(
                            target,
                            "read",
                            vec![QmlValue::String(line.to_string())],
                        );
                    }
                }
            }
            _ => {}
        }
    }
}

fn deliver_stream_chunk(
    engine: &mut Engine,
    object: ObjectId,
    prop: &str,
    full: &str,
    chunk: &str,
    parser_buffer: &mut String,
) {

    let Some(target) = stream_target(engine, object, prop) else {
        return;
    };
    match engine.type_name(target) {
        Some("StdioCollector") => {
            let _ = engine.set_property(target, "text", QmlValue::String(full.to_string()));
            let _ = engine.set_property(target, "data", QmlValue::String(full.to_string()));
        }
        Some("SplitParser") | Some("DataStreamParser") => {
            let _ = engine.set_property(target, "data", QmlValue::String(full.to_string()));
            let marker = split_marker(engine, target);
            parser_buffer.push_str(chunk);
            let mut start = 0usize;
            while let Some(relative) = parser_buffer[start..].find(&marker) {
                let end = start + relative;
                let line = parser_buffer[start..end].to_string();
                start = end + marker.len();
                let _ = engine.emit_signal_now(
                    target,
                    "read",
                    vec![QmlValue::String(line)],
                );
            }
            if start > 0 {
                parser_buffer.drain(..start);
            }
        }
        _ => {}
    }
}

fn finish_stream(
    engine: &mut Engine,
    object: ObjectId,
    prop: &str,
    full: &str,
    parser_buffer: &mut String,
) {
    let Some(target) = stream_target(engine, object, prop) else {
        return;
    };
    match engine.type_name(target) {
        Some("StdioCollector") => {
            let _ = engine.set_property(target, "text", QmlValue::String(full.to_string()));
            let _ = engine.set_property(target, "data", QmlValue::String(full.to_string()));
            let _ = engine.emit_signal(target, "streamFinished", vec![]);
        }
        Some("SplitParser") | Some("DataStreamParser") => {
            let _ = engine.set_property(target, "data", QmlValue::String(full.to_string()));
            if !parser_buffer.is_empty() {
                let line = std::mem::take(parser_buffer);
                let _ = engine.emit_signal_now(
                    target,
                    "read",
                    vec![QmlValue::String(line)],
                );
            }
        }
        _ => {}
    }
}

fn poll_process(
    engine: &mut Engine,
    object: ObjectId,
    native: &Rc<RefCell<ProcessNative>>,
) -> bool {
    if engine.object(object).is_none() {
        return false;
    }
    let (still_running, events) = {
        let mut state = native.borrow_mut();
        let Some(process) = state.process.as_mut() else {
            return false;
        };
        let still_running = process.poll_state();
        let events = process.drain_events();
        (still_running, events)
    };
    let mut emitted = false;
    let mut exit_event: Option<(i32, bool)> = None;
    for event in events {
        match event {
            kani_shell::io::ProcessEvent::Started { .. } => {}
            kani_shell::io::ProcessEvent::Stdout(chunk) => {
                let mut state = native.borrow_mut();
                state.stdout_bytes.extend_from_slice(&chunk);
                let full = String::from_utf8_lossy(&state.stdout_bytes).into_owned();
                let delta = String::from_utf8_lossy(&chunk).into_owned();
                deliver_stream_chunk(
                    engine,
                    object,
                    "stdout",
                    &full,
                    &delta,
                    &mut state.stdout_parser,
                );
                emitted = true;
            }
            kani_shell::io::ProcessEvent::Stderr(chunk) => {
                let mut state = native.borrow_mut();
                state.stderr_bytes.extend_from_slice(&chunk);
                let full = String::from_utf8_lossy(&state.stderr_bytes).into_owned();
                let delta = String::from_utf8_lossy(&chunk).into_owned();
                deliver_stream_chunk(
                    engine,
                    object,
                    "stderr",
                    &full,
                    &delta,
                    &mut state.stderr_parser,
                );
                emitted = true;
            }
            kani_shell::io::ProcessEvent::Exited { code, crashed } => {
                exit_event = Some((code, crashed));
            }
        }
    }
    if still_running {
        return emitted;
    }
    let (stdout_full, stderr_full, mut stdout_parser, mut stderr_parser) = {
        let mut state = native.borrow_mut();
        (
            String::from_utf8_lossy(&state.stdout_bytes).into_owned(),
            String::from_utf8_lossy(&state.stderr_bytes).into_owned(),
            std::mem::take(&mut state.stdout_parser),
            std::mem::take(&mut state.stderr_parser),
        )
    };
    finish_stream(engine, object, "stdout", &stdout_full, &mut stdout_parser);
    finish_stream(engine, object, "stderr", &stderr_full, &mut stderr_parser);
    let exit_event = exit_event.or_else(|| {
        let state = native.borrow();
        state
            .process
            .as_ref()
            .map(|process| (process.exit_code().unwrap_or(-1), process.crashed()))
    });
    {
        let mut state = native.borrow_mut();
        state.process.take();
    }
    let (code, crashed) = exit_event.unwrap_or((-1, true));
    {
        let mut state = native.borrow_mut();
        state.handling = true;
    }
    let _ = engine.set_property(object, "running", QmlValue::Bool(false));
    let _ = engine.set_property(object, "processId", QmlValue::Undefined);
    native.borrow_mut().handling = false;
    let _ = engine.emit_signal(
        object,
        "exited",
        vec![
            QmlValue::Number(code as f64),
            QmlValue::Number(if crashed { 1.0 } else { 0.0 }),
        ],
    );
    true
}

fn emit_process_exited(engine: &mut Engine, object: ObjectId, code: i32, crashed: bool) {
    let _ = engine.emit_signal(
        object,
        "exited",
        vec![
            QmlValue::Number(code as f64),
            QmlValue::Number(if crashed { 1.0 } else { 0.0 }),
        ],
    );
}

fn run_dry_process(
    engine: &mut Engine,
    object: ObjectId,
    shared: &SharedState,
    command: Vec<String>,
) {
    shared.borrow_mut().process_log.push(command);
    let _ = engine.set_property(object, "processId", QmlValue::Number(0.0));
    let _ = engine.emit_signal(object, "started", vec![]);
    deliver_process_output(engine, object, "", "");
    let _ = engine.set_property(object, "running", QmlValue::Bool(false));
    emit_process_exited(engine, object, 0, false);
}

fn start_process(
    engine: &mut Engine,
    object: ObjectId,
    shared: &SharedState,
    native: &Rc<RefCell<ProcessNative>>,
) {
    let command = read_command(engine, object);
    if command.is_empty() {
        {
            let mut state = native.borrow_mut();
            state.handling = true;
        }
        let _ = engine.set_property(object, "running", QmlValue::Bool(false));
        emit_process_exited(engine, object, -1, true);
        return;
    }
    if !process_allowed(shared, &command) {
        native.borrow_mut().reset_output();
        run_dry_process(engine, object, shared, command);
        return;
    }
    {
        let mut state = native.borrow_mut();
        state.stop_process();
    }
    shared.borrow_mut().process_log.push(command.clone());
    let config = build_process_config(engine, object, command);
    let mut process = kani_shell::io::Process::with_config(config);
    match process.start() {
        Ok(()) => {
            let pid = process.pid().unwrap_or(0);
            {
                let mut state = native.borrow_mut();
                state.process = Some(process);
            }
            let _ = engine.set_property(object, "processId", QmlValue::Number(pid as f64));
            let _ = engine.emit_signal(object, "started", vec![]);
        }
        Err(_) => {
            {
                let mut state = native.borrow_mut();
                state.handling = true;
            }
            let _ = engine.set_property(object, "running", QmlValue::Bool(false));
            let _ = engine.set_property(object, "processId", QmlValue::Undefined);
            emit_process_exited(engine, object, -1, true);
        }
    }
}

fn exec_process(
    engine: &mut Engine,
    object: ObjectId,
    shared: &SharedState,
    native: &Rc<RefCell<ProcessNative>>,
) {
    let command = read_command(engine, object);
    if command.is_empty() {
        let _ = engine.set_property(object, "running", QmlValue::Bool(false));
        emit_process_exited(engine, object, -1, true);
        return;
    }
    if !process_allowed(shared, &command) {
        native.borrow_mut().reset_output();
        run_dry_process(engine, object, shared, command);
        return;
    }
    {
        let mut state = native.borrow_mut();
        state.stop_process();
    }
    shared.borrow_mut().process_log.push(command.clone());
    let config = build_process_config(engine, object, command);
    let mut process = kani_shell::io::Process::with_config(config);
    match process.start() {
        Ok(()) => {
            let pid = process.pid().unwrap_or(0);
            let _ = engine.set_property(object, "processId", QmlValue::Number(pid as f64));
            let _ = engine.emit_signal(object, "started", vec![]);
            let code = process.wait();
            let crashed = process.crashed();
            let stdout = process.stdout_text();
            let stderr = process.stderr_text();
            deliver_process_output(engine, object, &stdout, &stderr);
            {
                let mut state = native.borrow_mut();
                state.handling = true;
            }
            let _ = engine.set_property(object, "running", QmlValue::Bool(false));
            let _ = engine.set_property(object, "processId", QmlValue::Undefined);
            emit_process_exited(engine, object, code, crashed);
        }
        Err(_) => {
            {
                let mut state = native.borrow_mut();
                state.handling = true;
            }
            let _ = engine.set_property(object, "running", QmlValue::Bool(false));
            let _ = engine.set_property(object, "processId", QmlValue::Undefined);
            emit_process_exited(engine, object, -1, true);
        }
    }
}

fn register_process_factory(
    engine: &mut Engine,
    shared: SharedState,
    registry: ProcessRegistry,
) {
    engine.register_native_factory("Process", move |engine, object| {
        let native = Rc::new(RefCell::new(ProcessNative::new()));
        registry.borrow_mut().push((object, Rc::downgrade(&native)));
        {
            let native = native.clone();
            let shared = shared.clone();
            engine.register_native_property_listener(
                object,
                "running",
                move |engine, object, _name, value| {
                    let mut state = native.borrow_mut();
                    if state.handling {
                        return;
                    }
                    if value.is_truthy() {
                        state.handling = true;
                        drop(state);
                        start_process(engine, object, &shared, &native);
                        native.borrow_mut().handling = false;
                    } else {
                        if !state
                            .process
                            .as_ref()
                            .is_some_and(|process| process.running())
                        {
                            return;
                        }
                        if let Some(process) = state.process.as_mut() {
                            process.terminate();
                        }
                        drop(state);
                        poll_process(engine, object, &native);
                    }
                },
            );
        }
        {
            let native = native.clone();
            engine.register_native_property_listener(
                object,
                "stdinEnabled",
                move |_engine, _object, _name, value| {
                    if !value.is_truthy() {
                        if let Ok(mut state) = native.try_borrow_mut() {
                            if let Some(process) = state.process.as_mut() {
                                process.close_stdin();
                            }
                        }
                    }
                },
            );
        }
        {
            let native = native.clone();
            engine.register_native_method(object, "kill", move |_engine, _object, _args| {
                let mut state = native.borrow_mut();
                if let Some(process) = state.process.as_mut() {
                    let _ = process.send_signal(9);
                }
                Ok(QmlValue::Undefined)
            });
        }
        {
            let native = native.clone();
            engine.register_native_method(object, "terminate", move |_engine, _object, _args| {
                let mut state = native.borrow_mut();
                if let Some(process) = state.process.as_mut() {
                    let _ = process.send_signal(15);
                }
                Ok(QmlValue::Undefined)
            });
        }
        {
            let native = native.clone();
            engine.register_native_method(object, "closeStdin", move |_engine, _object, _args| {
                let mut state = native.borrow_mut();
                if let Some(process) = state.process.as_mut() {
                    process.close_stdin();
                }
                Ok(QmlValue::Undefined)
            });
        }
        {
            let native = native.clone();
            engine.register_native_method(object, "write", move |_engine, _object, args| {
                let data = args.first().map(QmlValue::to_js_string).unwrap_or_default();
                let mut state = native.borrow_mut();
                if let Some(process) = state.process.as_mut() {
                    let _ = process.write_stdin(data.as_bytes());
                }
                Ok(QmlValue::Undefined)
            });
        }
        {
            let native = native.clone();
            engine.register_native_method(object, "signal", move |_engine, _object, args| {
                let signal = match args.first() {
                    Some(QmlValue::Number(value)) => *value as i32,
                    Some(QmlValue::String(name)) => match name.trim().to_ascii_lowercase().as_str() {
                        "hup" | "sighup" => 1,
                        "int" | "sigint" => 2,
                        "quit" | "sigquit" => 3,
                        "kill" | "sigkill" => 9,
                        "term" | "sigterm" => 15,
                        "cont" | "sigcont" => 18,
                        "stop" | "sigstop" => 19,
                        other => other.parse::<i32>().unwrap_or(15),
                    },
                    _ => 15,
                };
                let mut state = native.borrow_mut();
                if let Some(process) = state.process.as_mut() {
                    let _ = process.send_signal(signal);
                }
                Ok(QmlValue::Undefined)
            });
        }
        {
            let native = native.clone();
            let shared = shared.clone();
            engine.register_native_method(object, "exec", move |engine, object, _args| {
                {
                    let mut state = native.borrow_mut();
                    if state.handling {
                        return Ok(QmlValue::Undefined);
                    }
                    state.handling = true;
                }
                exec_process(engine, object, &shared, &native);
                native.borrow_mut().handling = false;
                Ok(QmlValue::Undefined)
            });
        }
        {
            let shared = shared.clone();
            engine.register_native_method(object, "startDetached", move |engine, object, _args| {
                let command = read_command(engine, object);
                if command.is_empty() {
                    return Ok(QmlValue::Undefined);
                }
                shared.borrow_mut().process_log.push(command.clone());
                if process_allowed(&shared, &command) {
                    let config = build_process_config(engine, object, command);
                    let _ = spawn_detached_config(&config);
                }
                Ok(QmlValue::Undefined)
            });
        }
        {
            let native = native.clone();
            let registry = registry.clone();
            engine.register_native_destroy_hook(object, move |_engine, object| {
                if let Ok(mut state) = native.try_borrow_mut() {
                    state.handling = true;
                    state.stop_process();
                }
                registry.borrow_mut().retain(|(id, _)| *id != object);
            });
        }
    });
}

fn register_raw_level_factory(engine: &mut Engine, shared: SharedState) {
    engine.register_native_factory("RawLevelSource", move |engine, object| {
        shared
            .borrow_mut()
            .raw_levels
            .insert(object, kani_shell::io::RawLevelSource::new());
        for prop in ["command", "bands", "framerate"] {
            let shared = shared.clone();
            engine.register_native_property_listener(object, prop, move |_engine, object, name, value| {
                let mut state = shared.borrow_mut();
                let Some(model) = state.raw_levels.get_mut(&object) else {
                    return;
                };
                match name {
                    "command" => {
                        model.set_command(value.to_js_string());
                    }
                    "bands" => {
                        model.set_bands(value.to_js_string().parse::<i32>().unwrap_or(128));
                    }
                    "framerate" => {
                        model.set_framerate(value.to_js_string().parse::<i32>().unwrap_or(30));
                    }
                    _ => {}
                }
            });
        }
        {
            let shared = shared.clone();
            engine.register_native_property_listener(object, "running", move |engine, object, _name, value| {
                let mut state = shared.borrow_mut();
                let Some(model) = state.raw_levels.get_mut(&object) else {
                    return;
                };
                if value.is_truthy() {
                    if model.request_start() {
                        let _ = model.take_start_order();
                        model.mark_started(object.0 as u32);
                    }
                } else {
                    model.stop();
                }
                let levels = model.levels().to_vec();
                let peak = model.peak();
                let count = model.frame_count();
                let error = model.error().to_string();
                drop(state);
                let _ = engine.set_property(
                    object,
                    "levels",
                    QmlValue::Array(levels.into_iter().map(|v| QmlValue::Number(v as f64)).collect()),
                );
                let _ = engine.set_property(object, "peak", QmlValue::Number(peak));
                let _ = engine.set_property(object, "frameCount", QmlValue::Number(count as f64));
                let _ = engine.set_property(object, "errorString", QmlValue::String(error));
            });
        }
        {
            let shared = shared.clone();
            engine.register_native_method(object, "restart", move |engine, object, _args| {
                {
                    let mut state = shared.borrow_mut();
                    if let Some(model) = state.raw_levels.get_mut(&object) {
                        model.restart();
                        model.stop_child();
                    }
                }
                let _ = engine.set_property(object, "running", QmlValue::Bool(true));
                let _ = engine.emit_signal(
                    object,
                    "exited",
                    vec![QmlValue::Number(0.0), QmlValue::Bool(false)],
                );
                Ok(QmlValue::Undefined)
            });
        }
    });
}

pub(crate) fn register_io_hooks(engine: &mut Engine, shared: SharedState) {
    let files: FileViewRegistry = Rc::new(RefCell::new(Vec::new()));
    let watch_hub = Rc::new(FileWatchHub::new());
    register_fileview_factory(engine, shared.clone(), files.clone(), watch_hub.clone());
    let processes: ProcessRegistry = Rc::new(RefCell::new(Vec::new()));
    register_process_factory(engine, shared.clone(), processes.clone());
    engine.register_native_flush_hook(move |engine| {
        let file_entries: Vec<(ObjectId, Rc<RefCell<FileNative>>)> = {
            let mut registry = files.borrow_mut();
            registry.retain(|(_, weak)| weak.upgrade().is_some());
            registry
                .iter()
                .filter_map(|(object, weak)| weak.upgrade().map(|native| (*object, native)))
                .collect()
        };
        // Real filesystem changes noticed by the background watcher wake the
        // matching FileView immediately without waiting for the poll tick.
        let dirty = watch_hub.take_dirty();
        if !dirty.is_empty() {
            for key in dirty {
                if let Some((object, native)) = file_entries
                    .iter()
                    .find(|(object, _)| object.0 as u64 == key)
                {
                    file_background_poll(engine, *object, native);
                }
            }
        }
        for (object, native) in &file_entries {
            file_poll(engine, *object, native);
            let (path, active) = {
                let state = native.borrow();
                let path = state.model.path().to_string();
                let active = state.model.watch_changes()
                    && !state.block_all_reads
                    && !path.is_empty();
                (path, active)
            };
            watch_hub.update(*object, &path, active);
        }
        let entries: Vec<(ObjectId, Rc<RefCell<ProcessNative>>)> = {
            let mut registry = processes.borrow_mut();
            registry.retain(|(_, weak)| weak.upgrade().is_some());
            registry
                .iter()
                .filter_map(|(object, weak)| weak.upgrade().map(|native| (*object, native)))
                .collect()
        };
        for (object, native) in entries {
            poll_process(engine, object, &native);
        }
    });
    register_raw_level_factory(engine, shared);
}
