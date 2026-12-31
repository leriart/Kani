//! Runtime configuration, injectable state and screen description.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::rc::Rc;
use std::cell::RefCell;

use qml_runtime::{ObjectId, QmlCacheConfig, QmlValue};

/// One headless screen exposed through `Quickshell.screens`.
#[derive(Debug, Clone, PartialEq)]
pub struct Screen {
    pub name: String,
    pub width: i32,
    pub height: i32,
    pub scale: f64,
    pub primary: bool,
    pub x: i32,
    pub y: i32,
}

impl Default for Screen {
    fn default() -> Self {
        Self {
            name: "KANI-1".into(),
            width: 1920,
            height: 1080,
            scale: 1.0,
            primary: true,
            x: 0,
            y: 0,
        }
    }
}

impl Screen {
    pub fn new(name: impl Into<String>, width: i32, height: i32, scale: f64, primary: bool) -> Self {
        Self {
            name: name.into(),
            width,
            height,
            scale,
            primary,
            x: 0,
            y: 0,
        }
    }

    pub fn to_qml(&self, virtual_x: i32) -> QmlValue {
        let mut map = BTreeMap::new();
        map.insert("name".into(), QmlValue::String(self.name.clone()));
        map.insert("width".into(), QmlValue::Number(self.width as f64));
        map.insert("height".into(), QmlValue::Number(self.height as f64));
        map.insert("scale".into(), QmlValue::Number(self.scale));
        map.insert("primary".into(), QmlValue::Bool(self.primary));
        map.insert("x".into(), QmlValue::Number(self.x as f64));
        map.insert("y".into(), QmlValue::Number(self.y as f64));
        map.insert("virtualX".into(), QmlValue::Number(virtual_x as f64));
        map.insert("virtualY".into(), QmlValue::Number(self.y as f64));
        map.insert(
            "devicePixelRatio".into(),
            QmlValue::Number(self.scale),
        );
        QmlValue::Map(map)
    }
}

/// Parse `KANI_SCREENS` (JSON array or `name:WxH[@scale]` comma-separated).
pub fn parse_screens(input: &str) -> Vec<Screen> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    if trimmed.starts_with('[') {
        if let Ok(json) = serde_json::from_str::<serde_json::Value>(trimmed) {
            let mut screens = Vec::new();
            if let Some(items) = json.as_array() {
                for item in items {
                    let name = item
                        .get("name")
                        .and_then(|v| v.as_str())
                        .unwrap_or("KANI")
                        .to_string();
                    let width = item
                        .get("width")
                        .and_then(|v| v.as_i64())
                        .unwrap_or(1920) as i32;
                    let height = item
                        .get("height")
                        .and_then(|v| v.as_i64())
                        .unwrap_or(1080) as i32;
                    let scale = item.get("scale").and_then(|v| v.as_f64()).unwrap_or(1.0);
                    let primary = item
                        .get("primary")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(screens.is_empty());
                    screens.push(Screen::new(name, width, height, scale, primary));
                }
            }
            if !screens.is_empty() {
                return screens;
            }
        }
    }
    let mut screens = Vec::new();
    for entry in trimmed.split([',', '\n', ';']) {
        let entry = entry.trim();
        if entry.is_empty() {
            continue;
        }
        let (name, rest) = entry
            .split_once(':')
            .map(|(a, b)| (a.trim(), b.trim()))
            .unwrap_or((entry, entry));
        let (dims, scale) = match rest.split_once('@') {
            Some((dims, scale)) => (
                dims,
                scale.trim().parse::<f64>().unwrap_or(1.0),
            ),
            None => (rest, 1.0),
        };
        let (width, height) = match dims.split_once(['x', 'X']) {
            Some((w, h)) => (
                w.trim().parse::<i32>().unwrap_or(1920),
                h.trim().parse::<i32>().unwrap_or(1080),
            ),
            None => (1920, 1080),
        };
        let primary = screens.is_empty();
        screens.push(Screen::new(name, width, height, scale, primary));
    }
    screens
}

fn default_screens() -> Vec<Screen> {
    if let Some(raw) = std::env::var_os("KANI_SCREENS") {
        let parsed = parse_screens(&raw.to_string_lossy());
        if !parsed.is_empty() {
            return parsed;
        }
    }
    vec![Screen::default()]
}

/// Configuration for [`crate::Runtime`]. All fields are injectable for tests.
#[derive(Debug, Clone)]
pub struct RuntimeConfig {
    /// Screens exposed by `Quickshell.screens`. `None` uses `KANI_SCREENS` or
    /// a single 1920x1080@1 headless screen.
    pub screens: Option<Vec<Screen>>,
    /// Environment variables returned by `Quickshell.env`. When
    /// `read_process_env` is true the process environment is used as fallback.
    pub env: BTreeMap<String, String>,
    pub read_process_env: bool,
    /// Advertised Quickshell compatibility version and feature list.
    pub version: (u32, u32, u32),
    pub features: Vec<String>,
    /// Virtual files readable/writable through `FileView` (never touches disk).
    pub files: BTreeMap<String, String>,
    /// Whether `FileView` may read real files not present in `files`.
    pub allow_real_reads: bool,
    /// Real filesystem writes are only permitted below one of these roots.
    pub write_roots: Vec<PathBuf>,
    /// Commands allowed to spawn for real in tests (`Process`). Empty means
    /// pure dry-run when `allow_real_processes` is false.
    pub allowed_processes: Vec<String>,
    /// Production shells spawn real `Process` commands. Tests keep this false
    /// so they stay deterministic and never touch the live session.
    pub allow_real_processes: bool,
    /// Theme icon map for `Quickshell.iconPath` / `hasThemeIcon`.
    pub icons: BTreeMap<String, String>,
    /// Initial clipboard text (`Quickshell.clipboardText`).
    pub clipboard_text: String,
    /// Strict QML loading (default false: Headless runtime is lenient).
    pub strict: bool,
    /// Persistent QML AST disk cache configuration (disabled by default;
    /// use [`RuntimeConfig::with_qml_cache`] or enable from the CLI).
    pub qml_cache: QmlCacheConfig,
}

impl Default for RuntimeConfig {
    fn default() -> Self {
        Self {
            screens: None,
            env: BTreeMap::new(),
            read_process_env: true,
            version: (0, 3, 2),
            features: vec!["raw-levels-stream".into()],
            files: BTreeMap::new(),
            allow_real_reads: true,
            write_roots: Vec::new(),
            allowed_processes: Vec::new(),
            allow_real_processes: false,
            icons: BTreeMap::new(),
            clipboard_text: String::new(),
            strict: false,
            qml_cache: QmlCacheConfig::default(),
        }
    }
}

impl RuntimeConfig {
    /// Config with no process environment fallback and no real filesystem reads.
    pub fn isolated() -> Self {
        Self {
            read_process_env: false,
            allow_real_reads: false,
            ..Self::default()
        }
    }

    pub fn with_screens(mut self, screens: Vec<Screen>) -> Self {
        self.screens = Some(screens);
        self
    }

    pub fn with_file(mut self, path: impl Into<String>, contents: impl Into<String>) -> Self {
        self.files.insert(path.into(), contents.into());
        self
    }

    pub fn with_env(mut self, key: impl Into<String>, value: impl Into<String>) -> Self {
        self.env.insert(key.into(), value.into());
        self
    }

    pub fn with_write_root(mut self, root: impl Into<PathBuf>) -> Self {
        self.write_roots.push(root.into());
        self
    }

    pub fn with_allowed_process(mut self, program: impl Into<String>) -> Self {
        self.allowed_processes.push(program.into());
        self
    }

    pub fn with_real_processes(mut self, enabled: bool) -> Self {
        self.allow_real_processes = enabled;
        self
    }

    pub fn with_icon(mut self, name: impl Into<String>, path: impl Into<String>) -> Self {
        self.icons.insert(name.into(), path.into());
        self
    }

    pub fn with_qml_cache(mut self, cache: QmlCacheConfig) -> Self {
        self.qml_cache = cache;
        self
    }
}

/// Mutable native state shared with QML object hooks.
pub(crate) struct RuntimeState {
    pub config: RuntimeConfig,
    pub screens: Vec<Screen>,
    pub clipboard: String,
    pub exec_log: Vec<Vec<String>>,
    pub process_log: Vec<Vec<String>>,
    pub files: BTreeMap<String, Vec<u8>>,
    /// Fonts loaded by QML `FontLoader` objects, keyed by resolved source.
    pub fonts: BTreeMap<String, LoadedFont>,
    pub raw_levels: HashMap<ObjectId, kani_shell::io::RawLevelSource>,
    pub variants: HashMap<ObjectId, VariantNativeState>,
}

#[derive(Debug, Clone)]
pub(crate) struct LoadedFont {
    pub name: String,
    pub source: String,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct VariantNativeState {
    pub current_index: i64,
    pub available_width: f64,
}

impl RuntimeState {
    pub fn new(config: RuntimeConfig) -> Self {
        let screens = config
            .screens
            .clone()
            .unwrap_or_else(default_screens);
        let clipboard = config.clipboard_text.clone();
        let files = config
            .files
            .iter()
            .map(|(path, text)| (path.clone(), text.as_bytes().to_vec()))
            .collect();
        Self {
            config,
            screens,
            clipboard,
            exec_log: Vec::new(),
            process_log: Vec::new(),
            files,
            fonts: BTreeMap::new(),
            raw_levels: HashMap::new(),
            variants: HashMap::new(),
        }
    }

    pub fn screens_qml(&self) -> QmlValue {
        let mut virtual_x = 0i32;
        let mut values = Vec::new();
        for screen in &self.screens {
            values.push(screen.to_qml(virtual_x));
            virtual_x += screen.width;
        }
        QmlValue::Array(values)
    }

    pub fn env(&self, name: &str) -> Option<String> {
        if let Some(value) = self.config.env.get(name) {
            return Some(value.clone());
        }
        if self.config.read_process_env {
            return std::env::var(name).ok();
        }
        None
    }
}

pub(crate) type SharedState = Rc<RefCell<RuntimeState>>;
