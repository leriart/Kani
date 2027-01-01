//! Headless `Quickshell.Io` runtime: safe FileView/JsonAdapter, dry-run
//! Process with collectors/parsers, and the pure `RawLevelSource` model.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Weak;
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use kani_shell::io::datastream::{CollectorBuffer, SplitBuffer};
use kani_shell::io::fileview::{FileError, FileSystem};
use kani_shell::io::socket::{
    AcceptedStream, ConnectTarget, ServerEvent, SocketConnection, SocketEvent, SocketServerHandle,
};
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
            ("waitForEnd", PropertyKind::Bool, QmlValue::Bool(true)),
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
                params: vec!["data".into()],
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
                params: vec!["data".into()],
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
                params: vec!["data".into()],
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
}

impl ProcessNative {
    fn new() -> Self {
        Self {
            handling: false,
            process: None,
            stdout_bytes: Vec::new(),
            stderr_bytes: Vec::new(),
        }
    }

    fn reset_output(&mut self) {
        self.stdout_bytes.clear();
        self.stderr_bytes.clear();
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

#[derive(Debug)]
enum StreamEntry {
    DataStream {
        pending: Vec<u8>,
        last_parser: Option<ObjectId>,
    },
    Base,
    Split {
        buffer: SplitBuffer,
        pending_lines: std::collections::VecDeque<Vec<u8>>,
    },
    Collector(CollectorBuffer),
}

type StreamRegistry = Rc<RefCell<HashMap<ObjectId, StreamEntry>>>;

fn read_string_prop(engine: &Engine, object: ObjectId, name: &str) -> String {
    match engine.get_property(object, name) {
        Ok(QmlValue::String(value)) => value,
        Ok(value) => value.to_js_string(),
        _ => String::new(),
    }
}

fn read_bool_prop(engine: &Engine, object: ObjectId, name: &str, default: bool) -> bool {
    engine
        .get_property(object, name)
        .map(|value| value.is_truthy())
        .unwrap_or(default)
}

fn update_collector_data(engine: &mut Engine, object: ObjectId, data: &[u8]) {
    let text = String::from_utf8_lossy(data).into_owned();
    let _ = engine.set_property(object, "text", QmlValue::String(text.clone()));
    let _ = engine.set_property(object, "data", QmlValue::String(text));
    let _ = engine.emit_signal_now(object, "dataChanged", Vec::new());
}

fn emit_parser_line(engine: &mut Engine, object: ObjectId, line: &[u8]) {
    let text = String::from_utf8_lossy(line).into_owned();
    let _ = engine.emit_signal_now(
        object,
        "read",
        vec![QmlValue::String(text)],
    );
}

fn active_parser(engine: &Engine, object: ObjectId) -> Option<ObjectId> {
    let raw = engine
        .get_property(object, "parser")
        .ok()
        .and_then(|value| value.as_object());
    match raw {
        Some(parser) if engine.object(parser).is_some() => Some(parser),
        _ => None,
    }
}

fn sync_datastream_parser(
    engine: &mut Engine,
    registry: &StreamRegistry,
    object: ObjectId,
) -> Option<ObjectId> {
    let raw = engine
        .get_property(object, "parser")
        .ok()
        .and_then(|value| value.as_object());
    let current = raw.filter(|id| engine.object(*id).is_some());
    if raw.is_some() && current.is_none() {
        let _ = engine.set_property(object, "parser", QmlValue::Undefined);
    }
    let (changed, pending) = {
        let mut reg = registry.borrow_mut();
        match reg.get_mut(&object) {
            Some(StreamEntry::DataStream { pending, last_parser }) => {
                let changed = *last_parser != current;
                if changed {
                    *last_parser = current;
                    let replay = if current.is_some() {
                        std::mem::take(pending)
                    } else {
                        Vec::new()
                    };
                    (true, replay)
                } else {
                    (false, Vec::new())
                }
            }
            _ => (false, Vec::new()),
        }
    };
    if changed {
        let _ = engine.emit_signal_now(object, "readerChanged", Vec::new());
        if let Some(parser) = current {
            if !pending.is_empty() {
                feed_stream_target(engine, registry, parser, &pending);
            }
        }
    }
    current
}

fn feed_stream_target(
    engine: &mut Engine,
    registry: &StreamRegistry,
    object: ObjectId,
    bytes: &[u8],
) {
    if engine.object(object).is_none() {
        return;
    }
    match engine.type_name(object) {
        Some("DataStream") => {
            if let Some(parser) = active_parser(engine, object) {
                if let Some(StreamEntry::DataStream { last_parser, .. }) =
                    registry.borrow_mut().get_mut(&object)
                {
                    *last_parser = Some(parser);
                }
                feed_stream_target(engine, registry, parser, bytes);
            } else if let Some(StreamEntry::DataStream { pending, .. }) =
                registry.borrow_mut().get_mut(&object)
            {
                pending.extend_from_slice(bytes);
            }
        }
        Some("SplitParser") => {
            let marker = read_string_prop(engine, object, "splitMarker");
            {
                let mut reg = registry.borrow_mut();
                match reg.get_mut(&object) {
                    Some(StreamEntry::Split { buffer: split, pending_lines }) => {
                        if split.marker() != marker.as_bytes() {
                            split.set_marker(marker.as_bytes());
                            pending_lines.extend(split.reparse());
                        }
                        pending_lines.extend(split.push(bytes));
                    }
                    _ => return,
                }
            }
            // Line dispatch is time-sliced by the IO flush hook so a huge
            // multi-megabyte stream (e.g. icon-index output) cannot block a
            // single flush/startup for seconds.
            engine.set_immediate_wakeup(true);
        }
        Some("StdioCollector") => {
            let wait_for_end = read_bool_prop(engine, object, "waitForEnd", true);
            let (data, changed) = {
                let mut reg = registry.borrow_mut();
                match reg.get_mut(&object) {
                    Some(StreamEntry::Collector(collector)) => {
                        collector.set_wait_for_end(wait_for_end);
                        let changed = collector.push(bytes);
                        (collector.data().to_vec(), changed)
                    }
                    _ => return,
                }
            };
            if changed {
                update_collector_data(engine, object, &data);
            }
        }
        Some("DataStreamParser") | Some("Base") => {
            emit_parser_line(engine, object, bytes);
        }
        _ => {}
    }
}

fn finish_stream_target(
    engine: &mut Engine,
    registry: &StreamRegistry,
    object: ObjectId,
) {
    if engine.object(object).is_none() {
        return;
    }
    match engine.type_name(object) {
        Some("DataStream") => {
            let parser = active_parser(engine, object);
            if let Some(StreamEntry::DataStream { pending, .. }) =
                registry.borrow_mut().get_mut(&object)
            {
                pending.clear();
            }
            if let Some(parser) = parser {
                finish_stream_target(engine, registry, parser);
            }
        }
        Some("SplitParser") => {
            let mut reg = registry.borrow_mut();
            if let Some(StreamEntry::Split { buffer: split, pending_lines }) = reg.get_mut(&object) {
                if let Some(line) = split.finish() {
                    pending_lines.push_back(line);
                }
                if !pending_lines.is_empty() {
                    engine.set_immediate_wakeup(true);
                }
            }
        }
        Some("StdioCollector") => {
            let wait_for_end = read_bool_prop(engine, object, "waitForEnd", true);
            let (data, changed) = {
                let mut reg = registry.borrow_mut();
                match reg.get_mut(&object) {
                    Some(StreamEntry::Collector(collector)) => {
                        collector.set_wait_for_end(wait_for_end);
                        let changed = collector.finish();
                        (collector.data().to_vec(), changed)
                    }
                    _ => return,
                }
            };
            if changed {
                update_collector_data(engine, object, &data);
            }
            let _ = engine.emit_signal_now(object, "streamFinished", Vec::new());
        }
        _ => {}
    }
}

fn clear_stream_target(registry: &StreamRegistry, object: ObjectId) {
    let mut reg = registry.borrow_mut();
    match reg.get_mut(&object) {
        Some(StreamEntry::DataStream { pending, .. }) => pending.clear(),
        Some(StreamEntry::Split { buffer: split, pending_lines }) => {
            split.clear();
            pending_lines.clear();
        }
        _ => {}
    }
}

fn stream_property_target(
    engine: &Engine,
    object: ObjectId,
    prop: &str,
) -> Option<ObjectId> {
    let target = engine
        .get_property(object, prop)
        .ok()
        .and_then(|value| value.as_object())?;
    engine.object(target).is_some().then_some(target)
}

fn feed_property_stream(
    engine: &mut Engine,
    registry: &StreamRegistry,
    source: ObjectId,
    prop: &str,
    bytes: &[u8],
) {
    if let Some(target) = stream_property_target(engine, source, prop) {
        feed_stream_target(engine, registry, target, bytes);
    }
}

fn finish_property_stream(
    engine: &mut Engine,
    registry: &StreamRegistry,
    source: ObjectId,
    prop: &str,
) {
    if let Some(target) = stream_property_target(engine, source, prop) {
        finish_stream_target(engine, registry, target);
    }
}

fn clear_object_parser(registry: &StreamRegistry, engine: &Engine, object: ObjectId) {
    if let Some(parser) = active_parser(engine, object) {
        clear_stream_target(registry, parser);
    }
}

/// Finish the parser attached to `object` without discarding buffered
/// complete lines. Used on disconnect: bytes already received (and possibly
/// already split into `pending_lines`) must still reach QML handlers, and a
/// trailing partial chunk is flushed by the parser's own `finish`.
fn finish_object_parser(engine: &mut Engine, registry: &StreamRegistry, object: ObjectId) {
    if let Some(parser) = active_parser(engine, object) {
        finish_stream_target(engine, registry, parser);
    }
}

fn deliver_process_output(
    engine: &mut Engine,
    registry: &StreamRegistry,
    object: ObjectId,
    stdout: &str,
    stderr: &str,
) {
    for (prop, output) in [("stdout", stdout), ("stderr", stderr)] {
        if !output.is_empty() {
            feed_property_stream(engine, registry, object, prop, output.as_bytes());
        }
        finish_property_stream(engine, registry, object, prop);
    }
}

fn register_stream_factory(engine: &mut Engine, registry: StreamRegistry) {
    {
        let registry = registry.clone();
        engine.register_native_factory("DataStream", move |engine, object| {
            registry.borrow_mut().insert(
                object,
                StreamEntry::DataStream {
                    pending: Vec::new(),
                    last_parser: None,
                },
            );
            let reg = registry.clone();
            engine.register_native_property_listener(
                object,
                "parser",
                move |engine, object, _name, _value| {
                    let _ = sync_datastream_parser(engine, &reg, object);
                },
            );
            let reg = registry.clone();
            engine.register_native_method(object, "onBytesAvailable", move |engine, object, _args| {
                let _ = sync_datastream_parser(engine, &reg, object);
                Ok(QmlValue::Undefined)
            });
            let reg = registry.clone();
            engine.register_native_method(object, "onReaderDestroyed", move |engine, object, _args| {
                let _ = engine.set_property(object, "parser", QmlValue::Undefined);
                let _ = sync_datastream_parser(engine, &reg, object);
                Ok(QmlValue::Undefined)
            });
            let registry = registry.clone();
            engine.register_native_destroy_hook(object, move |_engine, object| {
                registry.borrow_mut().remove(&object);
            });
        });
    }
    {
        let registry = registry.clone();
        engine.register_native_factory("DataStreamParser", move |engine, object| {
            registry.borrow_mut().insert(object, StreamEntry::Base);
            let registry = registry.clone();
            engine.register_native_destroy_hook(object, move |_engine, object| {
                registry.borrow_mut().remove(&object);
            });
        });
    }
    {
        let registry = registry.clone();
        engine.register_native_factory("SplitParser", move |engine, object| {
            let marker = read_string_prop(engine, object, "splitMarker");
            let marker = if engine.get_property(object, "splitMarker").is_ok() {
                marker
            } else {
                "\n".to_string()
            };
            registry
                .borrow_mut()
                .insert(
                    object,
                    StreamEntry::Split {
                        buffer: SplitBuffer::new(marker.as_bytes()),
                        pending_lines: std::collections::VecDeque::new(),
                    },
                );
            let reg = registry.clone();
            engine.register_native_property_listener(
                object,
                "splitMarker",
                move |engine, object, _name, value| {
                    let marker = value.to_js_string();
                    let lines = {
                        let mut regs = reg.borrow_mut();
                        match regs.get_mut(&object) {
                            Some(StreamEntry::Split { buffer: split, .. }) => {
                                split.set_marker(marker.as_bytes());
                                split.reparse()
                            }
                            _ => Vec::new(),
                        }
                    };
                    for line in lines {
                        emit_parser_line(engine, object, &line);
                    }
                },
            );
            let registry = registry.clone();
            engine.register_native_destroy_hook(object, move |_engine, object| {
                registry.borrow_mut().remove(&object);
            });
        });
    }
    {
        let registry = registry.clone();
        engine.register_native_factory("StdioCollector", move |engine, object| {
            let mut collector = CollectorBuffer::new();
            collector.set_wait_for_end(read_bool_prop(engine, object, "waitForEnd", true));
            registry
                .borrow_mut()
                .insert(object, StreamEntry::Collector(collector));
            let reg = registry.clone();
            engine.register_native_property_listener(
                object,
                "waitForEnd",
                move |_engine, object, _name, value| {
                    let mut regs = reg.borrow_mut();
                    if let Some(StreamEntry::Collector(collector)) = regs.get_mut(&object) {
                        collector.set_wait_for_end(value.is_truthy());
                    }
                },
            );
            let registry = registry.clone();
            engine.register_native_destroy_hook(object, move |_engine, object| {
                registry.borrow_mut().remove(&object);
            });
        });
    }
}

fn poll_process(
    engine: &mut Engine,
    object: ObjectId,
    native: &Rc<RefCell<ProcessNative>>,
    registry: &StreamRegistry,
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
                native.borrow_mut().stdout_bytes.extend_from_slice(&chunk);
                feed_property_stream(engine, registry, object, "stdout", &chunk);
                emitted = true;
            }
            kani_shell::io::ProcessEvent::Stderr(chunk) => {
                native.borrow_mut().stderr_bytes.extend_from_slice(&chunk);
                feed_property_stream(engine, registry, object, "stderr", &chunk);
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
    finish_property_stream(engine, registry, object, "stdout");
    finish_property_stream(engine, registry, object, "stderr");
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
    registry: &StreamRegistry,
    command: Vec<String>,
) {
    shared.borrow_mut().process_log.push(command);
    let _ = engine.set_property(object, "processId", QmlValue::Number(0.0));
    let _ = engine.emit_signal(object, "started", vec![]);
    deliver_process_output(engine, registry, object, "", "");
    let _ = engine.set_property(object, "running", QmlValue::Bool(false));
    emit_process_exited(engine, object, 0, false);
}

fn start_process(
    engine: &mut Engine,
    object: ObjectId,
    shared: &SharedState,
    native: &Rc<RefCell<ProcessNative>>,
    registry: &StreamRegistry,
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
        run_dry_process(engine, object, shared, registry, command);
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
    registry: &StreamRegistry,
) {
    let command = read_command(engine, object);
    if command.is_empty() {
        let _ = engine.set_property(object, "running", QmlValue::Bool(false));
        emit_process_exited(engine, object, -1, true);
        return;
    }
    if !process_allowed(shared, &command) {
        native.borrow_mut().reset_output();
        run_dry_process(engine, object, shared, registry, command);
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
            deliver_process_output(engine, registry, object, &stdout, &stderr);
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
    streams: StreamRegistry,
) {
    engine.register_native_factory("Process", move |engine, object| {
        let native = Rc::new(RefCell::new(ProcessNative::new()));
        registry.borrow_mut().push((object, Rc::downgrade(&native)));
        {
            let native = native.clone();
            let shared = shared.clone();
            let streams = streams.clone();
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
                        start_process(engine, object, &shared, &native, &streams);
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
                        poll_process(engine, object, &native, &streams);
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
        for method in ["onStarted", "onErrorOccurred", "onGlobalWorkingDirectoryChanged"] {
            engine.register_native_method(object, method, |_engine, _object, _args| {
                Ok(QmlValue::Undefined)
            });
        }
        {
            let native = native.clone();
            let streams = streams.clone();
            engine.register_native_method(object, "onStdoutReadyRead", move |engine, object, _args| {
                poll_process(engine, object, &native, &streams);
                Ok(QmlValue::Undefined)
            });
        }
        {
            let native = native.clone();
            let streams = streams.clone();
            engine.register_native_method(object, "onStderrReadyRead", move |engine, object, _args| {
                poll_process(engine, object, &native, &streams);
                Ok(QmlValue::Undefined)
            });
        }
        for (method, prop, signal) in [
            ("onStdoutParserDestroyed", "stdout", "stdoutParserChanged"),
            ("onStderrParserDestroyed", "stderr", "stderrParserChanged"),
        ] {
            let prop = prop.to_string();
            engine.register_native_method(object, method, move |engine, object, _args| {
                let _ = engine.set_property(object, &prop, QmlValue::Undefined);
                let _ = engine.emit_signal_now(object, signal, Vec::new());
                Ok(QmlValue::Undefined)
            });
        }
        {
            let native = native.clone();
            let shared = shared.clone();
            let streams = streams.clone();
            engine.register_native_method(object, "exec", move |engine, object, _args| {
                {
                    let mut state = native.borrow_mut();
                    if state.handling {
                        return Ok(QmlValue::Undefined);
                    }
                    state.handling = true;
                }
                exec_process(engine, object, &shared, &native, &streams);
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

const SOCKET_STATE_UNCONNECTED: i32 = 0;
const SOCKET_STATE_CONNECTING: i32 = 2;
const SOCKET_STATE_CONNECTED: i32 = 3;
const SOCKET_STATE_CLOSING: i32 = 6;

struct SocketNative {
    handling: bool,
    connection: Option<SocketConnection>,
    connected: bool,
    state: i32,
    target_connected: bool,
    disconnecting: bool,
    path: String,
    host: String,
    port: u16,
    error: String,
    error_code: i32,
}

impl SocketNative {
    fn new() -> Self {
        Self {
            handling: false,
            connection: None,
            connected: false,
            state: SOCKET_STATE_UNCONNECTED,
            target_connected: false,
            disconnecting: false,
            path: String::new(),
            host: String::new(),
            port: 0,
            error: String::new(),
            error_code: -1,
        }
    }
}

type SocketRegistry = Rc<RefCell<HashMap<ObjectId, Weak<RefCell<SocketNative>>>>>;

fn read_int_prop(engine: &Engine, object: ObjectId, name: &str) -> i32 {
    match engine.get_property(object, name) {
        Ok(QmlValue::Number(value)) => value as i32,
        Ok(value) => value.to_js_string().trim().parse::<i32>().unwrap_or(0),
        _ => 0,
    }
}

fn refresh_socket_target(engine: &Engine, object: ObjectId, native: &Rc<RefCell<SocketNative>>) {
    let path = read_string_prop(engine, object, "path");
    let host = read_string_prop(engine, object, "host");
    let port = read_int_prop(engine, object, "port").clamp(0, u16::MAX as i32) as u16;
    let mut state = native.borrow_mut();
    state.path = path;
    state.host = host;
    state.port = port;
}

fn socket_connect_target(
    path: &str,
    host: &str,
    port: u16,
) -> Option<ConnectTarget> {
    if !path.is_empty() {
        Some(ConnectTarget::Unix(path.into()))
    } else if !host.is_empty() && port > 0 {
        Some(ConnectTarget::Tcp {
            host: host.to_string(),
            port,
        })
    } else {
        None
    }
}

fn update_socket_props(
    engine: &mut Engine,
    object: ObjectId,
    native: &Rc<RefCell<SocketNative>>,
    connected: bool,
    state: i32,
) {
    let old_state = match engine.get_property(object, "connectionState") {
        Ok(QmlValue::Number(value)) => Some(value as i32),
        _ => None,
    };
    let old_connected = engine
        .get_property(object, "connected")
        .map(|value| value.is_truthy())
        .unwrap_or(false);
    if let Ok(mut guard) = native.try_borrow_mut() {
        guard.handling = true;
    }
    let state_changed = old_state != Some(state);
    if state_changed {
        let _ = engine.set_property(object, "connectionState", QmlValue::Number(state as f64));
    }
    if old_connected != connected {
        let _ = engine.set_property(object, "connected", QmlValue::Bool(connected));
    }
    if let Ok(mut guard) = native.try_borrow_mut() {
        guard.handling = false;
        guard.connected = connected;
        guard.state = state;
    }
    if !state_changed && old_connected != connected {
        let _ = engine.emit_signal(object, "connectionStateChanged", Vec::new());
    }
}

fn start_socket_connect(
    engine: &mut Engine,
    object: ObjectId,
    native: &Rc<RefCell<SocketNative>>,
) -> bool {
    refresh_socket_target(engine, object, native);
    let target = {
        let state = native.borrow();
        socket_connect_target(&state.path, &state.host, state.port)
    };
    let Some(target) = target else {
        return false;
    };
    let connection = SocketConnection::connect_background(target);
    {
        let mut state = native.borrow_mut();
        if let Some(old) = state.connection.replace(connection) {
            old.shutdown();
        }
        state.target_connected = true;
        state.disconnecting = false;
        state.error.clear();
        state.error_code = -1;
    }
    update_socket_props(engine, object, native, false, SOCKET_STATE_CONNECTING);
    true
}

fn invoke_socket_method(
    engine: &mut Engine,
    object: ObjectId,
    method: &str,
    args: Vec<QmlValue>,
) {
    if engine.function_def(object, method).is_some() {
        let _ = engine.invoke(object, method, args);
    }
}

fn poll_socket(
    engine: &mut Engine,
    object: ObjectId,
    native: &Rc<RefCell<SocketNative>>,
    registry: &StreamRegistry,
) -> bool {
    if engine.object(object).is_none() {
        return false;
    }
    let events = {
        let state = native.borrow();
        let mut events = Vec::new();
        if let Some(connection) = state.connection.as_ref() {
            while let Some(event) = connection.try_recv() {
                events.push(event);
            }
        }
        events
    };
    let mut changed = false;
    for event in events {
        match event {
            SocketEvent::Connected => {
                let cancelled = native.borrow().disconnecting;
                if cancelled {
                    if let Some(connection) = native.borrow().connection.as_ref() {
                        connection.shutdown();
                    }
                    continue;
                }
                update_socket_props(
                    engine,
                    object,
                    native,
                    true,
                    SOCKET_STATE_CONNECTED,
                );
                let _ = engine.emit_signal_now(object, "socketConnected", Vec::new());
                invoke_socket_method(engine, object, "onSocketConnected", Vec::new());
                changed = true;
            }
            SocketEvent::Data(bytes) => {
                if let Some(parser) = active_parser(engine, object) {
                    feed_stream_target(engine, registry, parser, &bytes);
                }
                changed = true;
            }
            SocketEvent::Error { kind, message } => {
                let connected = {
                    let mut state = native.borrow_mut();
                    state.error = message.clone();
                    state.error_code = kind.code();
                    state.connected
                };
                let _ = engine.set_property(object, "error", QmlValue::String(message));
                let _ = engine.set_property(
                    object,
                    "errorCode",
                    QmlValue::Number(kind.code() as f64),
                );
                let _ = engine.emit_signal(
                    object,
                    "error",
                    vec![QmlValue::Number(kind.code() as f64)],
                );
                invoke_socket_method(
                    engine,
                    object,
                    "onSocketError",
                    vec![QmlValue::Number(kind.code() as f64)],
                );
                if !connected {
                    let old = {
                        let mut state = native.borrow_mut();
                        state.target_connected = false;
                        state.disconnecting = false;
                        state.connection.take()
                    };
                    if let Some(connection) = old {
                        connection.shutdown();
                        drop(connection);
                    }
                    update_socket_props(
                        engine,
                        object,
                        native,
                        false,
                        SOCKET_STATE_UNCONNECTED,
                    );
                }
                changed = true;
            }
            SocketEvent::Disconnected => {
                let (old, was_connected, reconnect) = {
                    let mut state = native.borrow_mut();
                    let old = state.connection.take();
                    let was_connected = state.connected;
                    let reconnect = state.target_connected && !state.disconnecting;
                    state.disconnecting = false;
                    (old, was_connected, reconnect)
                };
                if let Some(connection) = old {
                    drop(connection);
                }
                // Drain complete lines queued for immediate delivery before
                // finishing the parser, so data received in the same poll
                // batch as Disconnected is not discarded by the time-sliced
                // drain.
                drain_pending_split_lines(engine, registry);
                finish_object_parser(engine, registry, object);
                update_socket_props(
                    engine,
                    object,
                    native,
                    false,
                    SOCKET_STATE_UNCONNECTED,
                );
                if was_connected {
                    let _ = engine.emit_signal_now(object, "socketDisconnected", Vec::new());
                    invoke_socket_method(
                        engine,
                        object,
                        "onSocketDisconnected",
                        Vec::new(),
                    );
                }
                changed = true;
                if reconnect {
                    start_socket_connect(engine, object, native);
                }
            }
        }
    }
    changed
}

fn qml_write_bytes(value: &QmlValue) -> Vec<u8> {
    match value {
        QmlValue::String(text) => text.as_bytes().to_vec(),
        QmlValue::Array(items) => items
            .iter()
            .filter_map(|item| match item {
                QmlValue::Number(value) => Some(*value as u8),
                _ => None,
            })
            .collect(),
        other => other.to_js_string().into_bytes(),
    }
}

fn register_socket_factory(
    engine: &mut Engine,
    sockets: SocketRegistry,
    streams: StreamRegistry,
) {
    engine.register_native_factory("Socket", move |engine, object| {
        let native = Rc::new(RefCell::new(SocketNative::new()));
        sockets.borrow_mut().insert(object, Rc::downgrade(&native));
        for prop in ["path", "host", "port"] {
            let native = native.clone();
            engine.register_native_property_listener(
                object,
                prop,
                move |engine, object, _name, _value| {
                    let (handling, should_connect) = {
                        let state = native.borrow();
                        (
                            state.handling,
                            state.target_connected && state.connection.is_none(),
                        )
                    };
                    if handling {
                        return;
                    }
                    refresh_socket_target(engine, object, &native);
                    if should_connect {
                        start_socket_connect(engine, object, &native);
                    }
                },
            );
        }
        {
            let native = native.clone();
            engine.register_native_property_listener(
                object,
                "connected",
                move |engine, object, _name, value| {
                    let want = value.is_truthy();
                    let handling = native.borrow().handling;
                    if handling {
                        return;
                    }
                    if want {
                        native.borrow_mut().target_connected = true;
                        let has_connection = native.borrow().connection.is_some();
                        if !has_connection {
                            let started = start_socket_connect(engine, object, &native);
                            if !started {
                                if let Ok(mut state) = native.try_borrow_mut() {
                                    state.handling = true;
                                }
                                let _ = engine.set_property(
                                    object,
                                    "connected",
                                    QmlValue::Bool(false),
                                );
                                if let Ok(mut state) = native.try_borrow_mut() {
                                    state.handling = false;
                                }
                            }
                        } else if !native.borrow().connected {
                            if let Ok(mut state) = native.try_borrow_mut() {
                                state.handling = true;
                            }
                            let _ = engine.set_property(
                                object,
                                "connected",
                                QmlValue::Bool(false),
                            );
                            if let Ok(mut state) = native.try_borrow_mut() {
                                state.handling = false;
                            }
                        }
                    } else {
                        {
                            let mut state = native.borrow_mut();
                            state.target_connected = false;
                        }
                        let has_connection =
                            native.borrow().connection.is_some();
                        let was_connected = native.borrow().connected;
                        if has_connection {
                            if let Some(connection) = native.borrow().connection.as_ref() {
                                connection.shutdown();
                            }
                            {
                                let mut state = native.borrow_mut();
                                state.disconnecting = true;
                            }
                            update_socket_props(
                                engine,
                                object,
                                &native,
                                was_connected,
                                SOCKET_STATE_CLOSING,
                            );
                        } else {
                            update_socket_props(
                                engine,
                                object,
                                &native,
                                false,
                                SOCKET_STATE_UNCONNECTED,
                            );
                            if was_connected {
                                invoke_socket_method(
                                    engine,
                                    object,
                                    "onSocketDisconnected",
                                    Vec::new(),
                                );
                            }
                        }
                    }
                },
            );
        }
        {
            engine.register_native_property_listener(
                object,
                "parser",
                move |engine, object, _name, _value| {
                    let _ = engine.emit_signal_now(object, "readerChanged", Vec::new());
                },
            );
        }
        {
            let native = native.clone();
            engine.register_native_method(object, "write", move |_engine, _object, args| {
                let data = args.first().map(qml_write_bytes).unwrap_or_default();
                let state = native.borrow();
                if state.connected {
                    if let Some(connection) = state.connection.as_ref() {
                        let _ = connection.write(&data);
                    }
                }
                Ok(QmlValue::Undefined)
            });
        }
        {
            let native = native.clone();
            engine.register_native_method(object, "flush", move |_engine, _object, _args| {
                let state = native.borrow();
                if state.connected {
                    if let Some(connection) = state.connection.as_ref() {
                        let _ = connection.flush();
                    }
                }
                Ok(QmlValue::Undefined)
            });
        }
        {
            let native = native.clone();
            let streams = streams.clone();
            engine.register_native_method(
                object,
                "waitForConnected",
                move |engine, object, args| {
                    let timeout_ms = args
                        .first()
                        .and_then(|value| match value {
                            QmlValue::Number(number) => Some(*number),
                            _ => value.to_js_string().trim().parse::<f64>().ok(),
                        })
                        .unwrap_or(5000.0)
                        .max(0.0);
                    let deadline = Instant::now() + Duration::from_millis(timeout_ms as u64);
                    native.borrow_mut().target_connected = true;
                    let already = native.borrow().connection.is_some();
                    if !already {
                        start_socket_connect(engine, object, &native);
                    }
                    loop {
                        poll_socket(engine, object, &native, &streams);
                        let (connected, has_connection, target) = {
                            let state = native.borrow();
                            (state.connected, state.connection.is_some(), state.target_connected)
                        };
                        if connected {
                            return Ok(QmlValue::Bool(true));
                        }
                        if !has_connection && !target {
                            return Ok(QmlValue::Bool(false));
                        }
                        if Instant::now() >= deadline {
                            return Ok(QmlValue::Bool(false));
                        }
                        std::thread::sleep(Duration::from_millis(2));
                    }
                },
            );
        }
        for method in ["onSocketConnected", "onSocketDisconnected", "onSocketError"] {
            engine.register_native_method(object, method, |_engine, _object, _args| {
                Ok(QmlValue::Undefined)
            });
        }
        {
            let native = native.clone();
            let sockets = sockets.clone();
            engine.register_native_destroy_hook(object, move |_engine, object| {
                let connection = native.borrow_mut().connection.take();
                if let Some(connection) = connection {
                    connection.shutdown();
                    drop(connection);
                }
                sockets.borrow_mut().remove(&object);
            });
        }
    });
}

struct ServerNative {
    handling: bool,
    active_target: bool,
    path: String,
    handler: Option<ObjectId>,
    server: Option<SocketServerHandle>,
    sockets: Vec<ObjectId>,
    bind_failed: bool,
    last_bind_attempt: Option<Instant>,
}

impl ServerNative {
    fn new() -> Self {
        Self {
            handling: false,
            active_target: false,
            path: String::new(),
            handler: None,
            server: None,
            sockets: Vec::new(),
            bind_failed: false,
            last_bind_attempt: None,
        }
    }
}

type ServerRegistry = Rc<RefCell<HashMap<ObjectId, Weak<RefCell<ServerNative>>>>>;

fn set_server_active_prop(
    engine: &mut Engine,
    object: ObjectId,
    native: &Rc<RefCell<ServerNative>>,
    active: bool,
    emit_status: bool,
) {
    let current = engine
        .get_property(object, "active")
        .map(|value| value.is_truthy())
        .unwrap_or(false);
    if let Ok(mut state) = native.try_borrow_mut() {
        state.handling = true;
    }
    if current != active {
        let _ = engine.set_property(object, "active", QmlValue::Bool(active));
    }
    if let Ok(mut state) = native.try_borrow_mut() {
        state.handling = false;
    }
    if emit_status {
        let _ = engine.emit_signal(object, "activeStatusChanged", Vec::new());
    }
}

fn stop_server_native(
    engine: &mut Engine,
    object: ObjectId,
    native: &Rc<RefCell<ServerNative>>,
) {
    let (was_active, server, sockets) = {
        let mut state = native.borrow_mut();
        let was_active = state.server.is_some();
        let sockets = std::mem::take(&mut state.sockets);
        let server = state.server.take();
        state.bind_failed = false;
        state.last_bind_attempt = None;
        (was_active, server, sockets)
    };
    drop(server);
    for socket in sockets {
        if engine.object(socket).is_some() {
            engine.destroy_object(socket);
        }
    }
    if was_active {
        set_server_active_prop(engine, object, native, false, true);
    } else {
        set_server_active_prop(engine, object, native, false, false);
    }
}

fn try_start_server(
    engine: &mut Engine,
    object: ObjectId,
    native: &Rc<RefCell<ServerNative>>,
) -> bool {
    let (path, handler) = {
        let state = native.borrow();
        (state.path.clone(), state.handler)
    };
    if path.is_empty() || handler.map(|id| engine.object(id).is_some()) != Some(true) {
        return false;
    }
    match SocketServerHandle::bind(&path) {
        Ok(server) => {
            {
                let mut state = native.borrow_mut();
                state.server = Some(server);
                state.bind_failed = false;
                state.last_bind_attempt = None;
            }
            set_server_active_prop(engine, object, native, true, true);
            true
        }
        Err(_) => {
            let mut state = native.borrow_mut();
            state.bind_failed = true;
            state.last_bind_attempt = Some(Instant::now());
            drop(state);
            set_server_active_prop(engine, object, native, false, true);
            false
        }
    }
}

fn sync_server(
    engine: &mut Engine,
    object: ObjectId,
    native: &Rc<RefCell<ServerNative>>,
    sockets: &SocketRegistry,
    streams: &StreamRegistry,
) {
    if engine.object(object).is_none() {
        return;
    }
    if native.borrow().handling {
        return;
    }
    let path = read_string_prop(engine, object, "path");
    let handler = engine
        .get_property(object, "handler")
        .ok()
        .and_then(|value| value.as_object())
        .filter(|id| engine.object(*id).is_some());
    {
        let mut state = native.borrow_mut();
        state.path = path;
        if state.handler != handler {
            state.handler = handler;
        }
        if !state.active_target && state.server.is_some() {
            drop(state);
            stop_server_native(engine, object, native);
            return;
        }
        if state.active_target && state.server.is_none() {
            let ready = !state.path.is_empty() && state.handler.is_some();
            if !ready {
                drop(state);
                set_server_active_prop(engine, object, native, false, false);
                return;
            }
            let retry = state
                .last_bind_attempt
                .map(|at| at.elapsed() >= Duration::from_millis(10))
                .unwrap_or(true);
            if !state.bind_failed || retry {
                drop(state);
                try_start_server(engine, object, native);
            }
        }
    }
    poll_server(engine, object, native, sockets, streams);
}

fn poll_server(
    engine: &mut Engine,
    object: ObjectId,
    native: &Rc<RefCell<ServerNative>>,
    sockets: &SocketRegistry,
    streams: &StreamRegistry,
) {
    if engine.object(object).is_none() {
        return;
    }
    let events = {
        let state = native.borrow();
        let mut events = Vec::new();
        if let Some(server) = state.server.as_ref() {
            while let Some(event) = server.try_recv() {
                events.push(event);
            }
        }
        events
    };
    for event in events {
        match event {
            ServerEvent::Connection(accepted) => {
                handle_server_connection(engine, object, native, accepted, sockets, streams);
            }
            ServerEvent::Error(_) => {}
        }
    }
    let mut state = native.borrow_mut();
    state.sockets.retain(|id| engine.object(*id).is_some());
}

fn attach_server_socket(
    engine: &mut Engine,
    socket_object: ObjectId,
    native: &Rc<RefCell<SocketNative>>,
    accepted: AcceptedStream,
) {
    let connection = SocketConnection::from_accepted(accepted);
    let old = {
        let mut state = native.borrow_mut();
        state.target_connected = true;
        state.disconnecting = false;
        state.error.clear();
        state.error_code = -1;
        state.connection.replace(connection)
    };
    if let Some(old) = old {
        old.shutdown();
        drop(old);
    }
    update_socket_props(
        engine,
        socket_object,
        native,
        true,
        SOCKET_STATE_CONNECTED,
    );
    let _ = engine.emit_signal_now(socket_object, "socketConnected", Vec::new());
    invoke_socket_method(engine, socket_object, "onSocketConnected", Vec::new());
}

fn handle_server_connection(
    engine: &mut Engine,
    server_object: ObjectId,
    native: &Rc<RefCell<ServerNative>>,
    accepted: AcceptedStream,
    sockets: &SocketRegistry,
    _streams: &StreamRegistry,
) {
    let handler = engine
        .get_property(server_object, "handler")
        .ok()
        .and_then(|value| value.as_object())
        .filter(|id| engine.object(*id).is_some())
        .or_else(|| native.borrow().handler);
    let Some(handler) = handler else {
        drop(accepted);
        return;
    };
    let socket_object = match engine.type_name(handler) {
        Some("Component") => {
            match engine.create_object_from_component(handler, Some(server_object), None) {
                Ok(created) if engine.type_name(created) == Some("Socket") => created,
                Ok(created) => {
                    engine.destroy_object(created);
                    drop(accepted);
                    return;
                }
                Err(_error) => {
                    drop(accepted);
                    return;
                }
            }
        }
        Some("Socket") => {
            let weak = sockets.borrow().get(&handler).cloned();
            let available = weak
                .and_then(|weak| weak.upgrade())
                .map(|native| {
                    let state = native.borrow();
                    state.connection.is_none() && !state.connected
                })
                .unwrap_or(false);
            if available {
                handler
            } else {
                engine.create_object("Socket", Some(server_object))
            }
        }
        _ => {
            drop(accepted);
            return;
        }
    };
    let socket_native = sockets
        .borrow()
        .get(&socket_object)
        .and_then(|weak| weak.upgrade());
    let Some(socket_native) = socket_native else {
        engine.destroy_object(socket_object);
        drop(accepted);
        return;
    };
    {
        let mut state = native.borrow_mut();
        if !state.sockets.contains(&socket_object) {
            state.sockets.push(socket_object);
        }
    }
    attach_server_socket(engine, socket_object, &socket_native, accepted);
    let _ = engine.emit_signal_now(
        server_object,
        "newConnection",
        vec![QmlValue::Object(socket_object)],
    );
    if engine.function_def(server_object, "onNewConnection").is_some() {
        let _ = engine.invoke(server_object, "onNewConnection", Vec::new());
    }
}

fn register_socket_server_factory(
    engine: &mut Engine,
    servers: ServerRegistry,
    sockets: SocketRegistry,
    streams: StreamRegistry,
) {
    engine.register_native_factory("SocketServer", move |engine, object| {
        let native = Rc::new(RefCell::new(ServerNative::new()));
        servers.borrow_mut().insert(object, Rc::downgrade(&native));
        for prop in ["active", "path", "handler"] {
            let native = native.clone();
            let sockets = sockets.clone();
            let streams = streams.clone();
            engine.register_native_property_listener(
                object,
                prop,
                move |engine, object, name, value| {
                    if native.borrow().handling {
                        return;
                    }
                    if name == "active" {
                        native.borrow_mut().active_target = value.is_truthy();
                    }
                    sync_server(engine, object, &native, &sockets, &streams);
                },
            );
        }
        {
            let native = native.clone();
            let sockets = sockets.clone();
            let streams = streams.clone();
            engine.register_native_method(object, "listen", move |engine, object, _args| {
                native.borrow_mut().active_target = true;
                sync_server(engine, object, &native, &sockets, &streams);
                let active = engine
                    .get_property(object, "active")
                    .map(|value| value.is_truthy())
                    .unwrap_or(false);
                Ok(QmlValue::Bool(active))
            });
        }
        {
            let native = native.clone();
            let sockets = sockets.clone();
            let streams = streams.clone();
            engine.register_native_method(object, "onNewConnection", move |engine, object, _args| {
                poll_server(engine, object, &native, &sockets, &streams);
                Ok(QmlValue::Undefined)
            });
        }
        {
            let native = native.clone();
            let servers = servers.clone();
            engine.register_native_destroy_hook(object, move |engine, object| {
                stop_server_native(engine, object, &native);
                let mut state = native.borrow_mut();
                state.handler = None;
                drop(state);
                servers.borrow_mut().remove(&object);
            });
        }
    });
}

fn sync_datastream_parsers(engine: &mut Engine, registry: &StreamRegistry) {
    let ids: Vec<ObjectId> = registry
        .borrow()
        .iter()
        .filter_map(|(id, entry)| {
            matches!(entry, StreamEntry::DataStream { .. }).then_some(*id)
        })
        .collect();
    for id in ids {
        if engine.object(id).is_some() {
            let _ = sync_datastream_parser(engine, registry, id);
        }
    }
}

/// Dispatch queued SplitParser lines with a small time budget so large stream
/// outputs are processed incrementally across loop iterations.
fn drain_pending_split_lines(engine: &mut Engine, registry: &StreamRegistry) {
    let start = std::time::Instant::now();
    let budget = std::time::Duration::from_millis(4);
    let ids: Vec<ObjectId> = registry
        .borrow()
        .iter()
        .filter_map(|(id, entry)| match entry {
            StreamEntry::Split { pending_lines, .. } if !pending_lines.is_empty() => Some(*id),
            _ => None,
        })
        .collect();
    let mut pending_any = false;
    for id in ids {
        if engine.object(id).is_none() {
            continue;
        }
        loop {
            if start.elapsed() >= budget {
                pending_any = true;
                break;
            }
            let line = {
                let mut reg = registry.borrow_mut();
                match reg.get_mut(&id) {
                    Some(StreamEntry::Split { pending_lines, .. }) => pending_lines.pop_front(),
                    _ => None,
                }
            };
            let Some(line) = line else { break };
            emit_parser_line(engine, id, &line);
        }
    }
    if !pending_any {
        pending_any = registry.borrow().values().any(|entry| {
            matches!(entry, StreamEntry::Split { pending_lines, .. } if !pending_lines.is_empty())
        });
    }
    engine.set_immediate_wakeup(pending_any);
}

pub(crate) fn register_io_hooks(engine: &mut Engine, shared: SharedState) {
    let files: FileViewRegistry = Rc::new(RefCell::new(Vec::new()));
    let watch_hub = Rc::new(FileWatchHub::new());
    register_fileview_factory(engine, shared.clone(), files.clone(), watch_hub.clone());
    let streams: StreamRegistry = Rc::new(RefCell::new(HashMap::new()));
    register_stream_factory(engine, streams.clone());
    let sockets: SocketRegistry = Rc::new(RefCell::new(HashMap::new()));
    register_socket_factory(engine, sockets.clone(), streams.clone());
    let servers: ServerRegistry = Rc::new(RefCell::new(HashMap::new()));
    register_socket_server_factory(
        engine,
        servers.clone(),
        sockets.clone(),
        streams.clone(),
    );
    {
        let registry = streams.clone();
        engine.register_native_global_destroy_hook(move |_engine, object| {
            registry.borrow_mut().remove(&object);
        });
    }
    let processes: ProcessRegistry = Rc::new(RefCell::new(Vec::new()));
    register_process_factory(engine, shared.clone(), processes.clone(), streams.clone());
    let flush_streams = streams.clone();
    let flush_sockets = sockets.clone();
    let flush_servers = servers.clone();
    engine.register_native_flush_hook(move |engine| {
        sync_datastream_parsers(engine, &flush_streams);
        let socket_entries: Vec<(ObjectId, Rc<RefCell<SocketNative>>)> = {
            let mut registry = flush_sockets.borrow_mut();
            registry.retain(|_, weak| weak.upgrade().is_some());
            registry
                .iter()
                .filter_map(|(object, weak)| weak.upgrade().map(|native| (*object, native)))
                .collect()
        };
        for (object, native) in socket_entries {
            poll_socket(engine, object, &native, &flush_streams);
        }
        let server_entries: Vec<(ObjectId, Rc<RefCell<ServerNative>>)> = {
            let mut registry = flush_servers.borrow_mut();
            registry.retain(|_, weak| weak.upgrade().is_some());
            registry
                .iter()
                .filter_map(|(object, weak)| weak.upgrade().map(|native| (*object, native)))
                .collect()
        };
        for (object, native) in server_entries {
            sync_server(
                engine,
                object,
                &native,
                &flush_sockets,
                &flush_streams,
            );
        }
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
            poll_process(engine, object, &native, &flush_streams);
        }
        drain_pending_split_lines(engine, &flush_streams);
    });
    register_raw_level_factory(engine, shared);
}
