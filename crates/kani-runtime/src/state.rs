//! Runtime configuration, injectable state and screen description.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::JoinHandle;

use kani_shell::media::MediaBackend;

use crate::qt_dialogs::{DialogBackend, DialogState};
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
    pub fn new(
        name: impl Into<String>,
        width: i32,
        height: i32,
        scale: f64,
        primary: bool,
    ) -> Self {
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
        map.insert("devicePixelRatio".into(), QmlValue::Number(self.scale));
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
                    let width = item.get("width").and_then(|v| v.as_i64()).unwrap_or(1920) as i32;
                    let height = item.get("height").and_then(|v| v.as_i64()).unwrap_or(1080) as i32;
                    let raw_scale = item.get("scale").and_then(|v| v.as_f64()).unwrap_or(1.0);
                    let scale = if raw_scale.is_finite() && raw_scale > 0.0 {
                        raw_scale
                    } else {
                        1.0
                    };
                    let primary = item
                        .get("primary")
                        .and_then(|v| v.as_bool())
                        .unwrap_or(screens.is_empty());
                    let mut screen = Screen::new(name, width, height, scale, primary);
                    screen.x = item
                        .get("x")
                        .and_then(|v| v.as_i64())
                        .and_then(|value| i32::try_from(value).ok())
                        .unwrap_or(0);
                    screen.y = item
                        .get("y")
                        .and_then(|v| v.as_i64())
                        .and_then(|value| i32::try_from(value).ok())
                        .unwrap_or(0);
                    screens.push(screen);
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
            Some((dims, scale)) => {
                let parsed = scale.trim().parse::<f64>().unwrap_or(1.0);
                (
                    dims,
                    if parsed.is_finite() && parsed > 0.0 {
                        parsed
                    } else {
                        1.0
                    },
                )
            }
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

/// Explicit audio backend selection injected through [`RuntimeConfig`].
/// Environment overrides (`KANI_AUDIO_BACKEND` / `KANI_AUDIO_SINK`) are only
/// honoured when the field is [`AudioBackendConfig::Auto`] (or when the
/// caller resolves via [`AudioBackendConfig::from_environment`]), and a real
/// device/process is only ever used when `RuntimeConfig` also permits real
/// processes and the component is not isolated.
#[derive(Debug, Clone, PartialEq)]
pub enum AudioBackendConfig {
    /// Use environment overrides, then the first available PCM player on
    /// `PATH` (pw-cat/pw-play/paplay/ffplay/aplay/cat); deterministic
    /// capture/null fallback when none is available.
    Auto,
    /// Always use the deterministic capture/null sink (no device, no child
    /// process). Capture samples remain observable in tests.
    Capture,
    /// Spawn the given PCM player executable (bare name resolved through
    /// `PATH`, or an explicit path such as a test mock). Raw f32le PCM is
    /// written to its stdin; the child is killed/reaped on stop, destroy
    /// and reload.
    Command {
        program: String,
        kind: AudioPlayerKind,
    },
}

impl Default for AudioBackendConfig {
    fn default() -> Self {
        AudioBackendConfig::Auto
    }
}

/// Argument profile for an external PCM player process (mirrors
/// `kani_media::PlayerCommandKind` without a cross-crate dependency).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioPlayerKind {
    PwCat,
    PwPlay,
    PaPlay,
    Ffplay,
    APlay,
    /// No arguments; raw f32le PCM on stdin (e.g. `cat`, test mocks).
    Generic,
}

impl AudioPlayerKind {
    pub fn label(self) -> &'static str {
        match self {
            AudioPlayerKind::PwCat => "pw-cat",
            AudioPlayerKind::PwPlay => "pw-play",
            AudioPlayerKind::PaPlay => "paplay",
            AudioPlayerKind::Ffplay => "ffplay",
            AudioPlayerKind::APlay => "aplay",
            AudioPlayerKind::Generic => "generic",
        }
    }

    pub fn program_name(self) -> &'static str {
        match self {
            AudioPlayerKind::PwCat => "pw-cat",
            AudioPlayerKind::PwPlay => "pw-play",
            AudioPlayerKind::PaPlay => "paplay",
            AudioPlayerKind::Ffplay => "ffplay",
            AudioPlayerKind::APlay => "aplay",
            AudioPlayerKind::Generic => "cat",
        }
    }

    /// Resolves a backend label to its argument profile; `None` if unknown.
    pub fn from_label(label: &str) -> Option<Self> {
        match label.trim().to_ascii_lowercase().as_str() {
            "pw-cat" | "pwcat" => Some(AudioPlayerKind::PwCat),
            "pw-play" | "pwplay" => Some(AudioPlayerKind::PwPlay),
            "paplay" | "pa-play" => Some(AudioPlayerKind::PaPlay),
            "ffplay" => Some(AudioPlayerKind::Ffplay),
            "aplay" => Some(AudioPlayerKind::APlay),
            "cat" | "generic" | "mock" => Some(AudioPlayerKind::Generic),
            _ => None,
        }
    }
}

/// Environment variable selecting the audio backend
/// (`capture`/`off`/`null`/`memory`, a player label such as `pw-play`, or
/// `auto`).
pub const KANI_AUDIO_BACKEND_ENV: &str = "KANI_AUDIO_BACKEND";
/// Environment variable giving the explicit audio player executable.
pub const KANI_AUDIO_SINK_ENV: &str = "KANI_AUDIO_SINK";

fn audio_env_trimmed(name: &str) -> Option<String> {
    std::env::var(name).ok().and_then(|value| {
        let trimmed = value.trim().to_string();
        (!trimmed.is_empty()).then_some(trimmed)
    })
}

/// True when `program` (bare name or path) is an existing file, searching
/// `path_override` (or the process `PATH`) for bare names. Never spawns a
/// process or touches an audio device.
pub fn audio_program_available(program: &str, path_override: Option<&str>) -> bool {
    if program.trim().is_empty() {
        return false;
    }
    if program.contains('/') || program.contains('\\') {
        return Path::new(program).is_file();
    }
    let dirs: Vec<PathBuf> = match path_override {
        Some(raw) => std::env::split_paths(raw).collect(),
        None => match std::env::var_os("PATH") {
            Some(paths) => std::env::split_paths(&paths).collect(),
            None => Vec::new(),
        },
    };
    dirs.iter().any(|dir| dir.join(program).is_file())
}

/// Resolves an [`AudioBackendConfig`] to the concrete backend that may be
/// used, honouring `allow_real` (isolated/tests must pass `false`, which
/// always yields [`AudioBackendConfig::Capture`]). `path_override` replaces
/// the process `PATH` for deterministic tests with mock commands.
pub fn resolve_audio_backend_config(
    config: &AudioBackendConfig,
    allow_real: bool,
    path_override: Option<&str>,
) -> AudioBackendConfig {
    if !allow_real {
        return AudioBackendConfig::Capture;
    }
    match config {
        AudioBackendConfig::Capture => AudioBackendConfig::Capture,
        AudioBackendConfig::Command { program, kind } => {
            if audio_program_available(program, path_override) {
                AudioBackendConfig::Command {
                    program: program.clone(),
                    kind: *kind,
                }
            } else {
                AudioBackendConfig::Capture
            }
        }
        AudioBackendConfig::Auto => {
            if let Some(program) = audio_env_trimmed(KANI_AUDIO_SINK_ENV) {
                let file_name = Path::new(&program)
                    .file_stem()
                    .and_then(|name| name.to_str())
                    .unwrap_or(&program)
                    .to_string();
                let kind =
                    AudioPlayerKind::from_label(&file_name).unwrap_or(AudioPlayerKind::Generic);
                return AudioBackendConfig::Command { program, kind };
            }
            if let Some(raw) = audio_env_trimmed(KANI_AUDIO_BACKEND_ENV) {
                let lower = raw.to_ascii_lowercase();
                match lower.as_str() {
                    "capture" | "off" | "null" | "memory" | "none" => {
                        return AudioBackendConfig::Capture;
                    }
                    "auto" | "detect" => {}
                    _ => {
                        if let Some(kind) = AudioPlayerKind::from_label(&lower) {
                            let program = kind.program_name().to_string();
                            return if audio_program_available(&program, path_override) {
                                AudioBackendConfig::Command { program, kind }
                            } else {
                                AudioBackendConfig::Capture
                            };
                        }
                        return AudioBackendConfig::Capture;
                    }
                }
            }
            for kind in [
                AudioPlayerKind::PwCat,
                AudioPlayerKind::PwPlay,
                AudioPlayerKind::PaPlay,
                AudioPlayerKind::Ffplay,
                AudioPlayerKind::APlay,
                AudioPlayerKind::Generic,
            ] {
                let program = kind.program_name().to_string();
                if audio_program_available(&program, path_override) {
                    return AudioBackendConfig::Command { program, kind };
                }
            }
            AudioBackendConfig::Capture
        }
    }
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
    /// Directories scanned for Freedesktop icon themes (empty disables disk
    /// lookup; the injected `icons` map is always checked first).
    pub icon_search_paths: Vec<PathBuf>,
    /// Initial clipboard text (`Quickshell.clipboardText`).
    pub clipboard_text: String,
    /// Strict QML loading (default false: Headless runtime is lenient).
    pub strict: bool,
    /// Persistent QML AST disk cache configuration (disabled by default;
    /// use [`RuntimeConfig::with_qml_cache`] or enable from the CLI).
    pub qml_cache: QmlCacheConfig,
    /// Explicit D-Bus address for live desktop service backends (`session`,
    /// `system`, or a private `unix:path=...` address). `None` keeps all
    /// services in their safe in-memory offline mode. When set without the
    /// split addresses below, both session and system services use this
    /// address (legacy single-worker compatibility).
    pub service_bus_address: Option<String>,
    /// Session-bus address for MPRIS, tray/DBusMenu and notifications.
    pub service_session_bus_address: Option<String>,
    /// System-bus address for UPower/PowerProfiles, NetworkManager and BlueZ.
    pub service_system_bus_address: Option<String>,
    /// Adaptive fallback interval for the live D-Bus workers. Signal
    /// subscriptions (`PropertiesChanged`, `NameOwnerChanged`,
    /// `InterfacesAdded/Removed`, tray/notification signals) are the primary
    /// refresh path and reset this timer; the value only bounds how often a
    /// quiet service is re-read, backing off ×2 up to 30s while unchanged.
    pub service_poll_interval_ms: u64,
    /// Enables the live polkit authentication agent on the configured system
    /// bus when a PAM helper backend is available.
    pub polkit_agent_enabled: bool,
    /// External PAM helper executable speaking the length-prefixed JSON
    /// protocol (`kani-pam-helper` compatible). `None` keeps PAM in the local
    /// in-memory fallback mode.
    pub pam_helper: Option<PathBuf>,
    /// Extra arguments passed to the PAM helper executable.
    pub pam_helper_args: Vec<String>,
    /// PAM service name (default `login` for PamContext, `polkit-1` for
    /// polkit).
    pub pam_service: Option<String>,
    /// Injectable `pw-dump` JSON snapshot used for PipeWire state tests.
    pub pipewire_dump: Option<String>,
    /// Optional greetd Unix socket path (offline when absent).
    pub greetd_socket: Option<PathBuf>,
    /// Injectable deterministic backend for QtQuick.Dialogs / Qt.labs.platform.
    pub dialog_backend: DialogBackend,
    /// When true, `Quickshell.reload()` only queues a reload request and the
    /// embedding host/runtime emits `reloadCompleted`/`reloadFailed` after it
    /// has loaded the new generation. Headless standalone runtimes default to
    /// false and complete the request in place.
    pub managed_reload: bool,
    /// Audio output backend for `SoundEffect`/`AudioOutput`/`MediaPlayer`.
    /// Defaults to [`AudioBackendConfig::Auto`], which resolves the
    /// `KANI_AUDIO_BACKEND`/`KANI_AUDIO_SINK` environment overrides and then
    /// the first available PCM player, falling back deterministically to the
    /// capture/null sink. Real processes are spawned only when
    /// `allow_real_processes` is true and the runtime is not isolated.
    pub audio_backend: AudioBackendConfig,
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
            icon_search_paths: default_icon_search_paths(),
            clipboard_text: String::new(),
            strict: false,
            qml_cache: QmlCacheConfig::default(),
            service_bus_address: None,
            service_session_bus_address: None,
            service_system_bus_address: None,
            service_poll_interval_ms: 2000,
            polkit_agent_enabled: false,
            pam_helper: None,
            pam_helper_args: Vec::new(),
            pam_service: None,
            pipewire_dump: None,
            greetd_socket: None,
            dialog_backend: DialogBackend::default(),
            managed_reload: false,
            audio_backend: AudioBackendConfig::Auto,
        }
    }
}

impl RuntimeConfig {
    /// Config with no process environment fallback and no real filesystem reads.
    pub fn isolated() -> Self {
        Self {
            read_process_env: false,
            allow_real_reads: false,
            icon_search_paths: Vec::new(),
            allow_real_processes: false,
            audio_backend: AudioBackendConfig::Capture,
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

    pub fn with_icon_search_path(mut self, path: impl Into<PathBuf>) -> Self {
        self.icon_search_paths.push(path.into());
        self
    }

    pub fn with_icon_theme_dir(self, path: impl Into<PathBuf>) -> Self {
        self.with_icon_search_path(path)
    }

    pub fn with_qml_cache(mut self, cache: QmlCacheConfig) -> Self {
        self.qml_cache = cache;
        self
    }

    /// Enables live D-Bus service backends against an explicit address (use a
    /// private `dbus-daemon` address in tests; `session`/`system` opt into the
    /// live desktop buses).
    pub fn with_service_bus_address(mut self, address: impl Into<String>) -> Self {
        self.service_bus_address = Some(address.into());
        self
    }

    /// Configures the session-bus address used by MPRIS, tray and
    /// notifications workers.
    pub fn with_service_session_bus_address(mut self, address: impl Into<String>) -> Self {
        self.service_session_bus_address = Some(address.into());
        self
    }

    /// Configures the system-bus address used by UPower, NetworkManager and
    /// BlueZ workers.
    pub fn with_service_system_bus_address(mut self, address: impl Into<String>) -> Self {
        self.service_system_bus_address = Some(address.into());
        self
    }

    pub fn with_service_poll_interval_ms(mut self, ms: u64) -> Self {
        self.service_poll_interval_ms = ms.max(20);
        self
    }

    /// Enables or disables the live polkit D-Bus authentication agent.
    pub fn with_polkit_agent(mut self, enabled: bool) -> Self {
        self.polkit_agent_enabled = enabled;
        self
    }

    /// Configures the external PAM helper executable and optional arguments.
    pub fn with_pam_helper(
        mut self,
        helper: impl Into<PathBuf>,
        args: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        self.pam_helper = Some(helper.into());
        self.pam_helper_args = args.into_iter().map(Into::into).collect();
        self
    }

    /// Overrides the PAM service name used by PamContext/polkit.
    pub fn with_pam_service(mut self, service: impl Into<String>) -> Self {
        self.pam_service = Some(service.into());
        self
    }

    /// Injects a `pw-dump` JSON document for the PipeWire model without
    /// spawning `pw-dump`.
    pub fn with_pipewire_dump(mut self, dump: impl Into<String>) -> Self {
        self.pipewire_dump = Some(dump.into());
        self
    }

    /// Enables the greetd client against an explicit Unix socket path.
    pub fn with_greetd_socket(mut self, path: impl Into<PathBuf>) -> Self {
        self.greetd_socket = Some(path.into());
        self
    }

    pub fn with_dialog_backend(mut self, backend: DialogBackend) -> Self {
        self.dialog_backend = backend;
        self
    }

    pub fn with_dialog_file_selection(
        mut self,
        files: impl IntoIterator<Item = impl Into<String>>,
    ) -> Self {
        self.dialog_backend = self.dialog_backend.with_file_selection(files);
        self
    }

    pub fn with_dialog_folder_selection(mut self, folder: impl Into<String>) -> Self {
        self.dialog_backend = self.dialog_backend.with_folder_selection(folder);
        self
    }

    pub fn with_dialog_color_selection(mut self, color: impl Into<String>) -> Self {
        self.dialog_backend = self.dialog_backend.with_color_selection(color);
        self
    }

    /// Mark this runtime as host-managed for reload completion.
    pub fn with_managed_reload(mut self, managed: bool) -> Self {
        self.managed_reload = managed;
        self
    }

    /// Sets the explicit audio output backend (see
    /// [`AudioBackendConfig`]). Production shells keep
    /// [`AudioBackendConfig::Auto`] (environment overrides +
    /// `pw-play`/`paplay`/`aplay`/`ffplay` detection) with the
    /// deterministic capture fallback; tests inject a mock command path
    /// or [`AudioBackendConfig::Capture`].
    pub fn with_audio_backend(mut self, backend: AudioBackendConfig) -> Self {
        self.audio_backend = backend;
        self
    }

    /// Resolves the effective audio backend for this config. Real
    /// processes require `allow_real_processes`; isolated configs always
    /// resolve to capture and never open a device.
    pub fn resolved_audio_backend(&self) -> AudioBackendConfig {
        resolve_audio_backend_config(&self.audio_backend, self.allow_real_processes, None)
    }
}

/// Standard XDG icon theme search directories.
pub(crate) fn default_icon_search_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    let mut push = |path: PathBuf| {
        if !path.as_os_str().is_empty() && !paths.contains(&path) {
            paths.push(path);
        }
    };
    if let Some(home) = std::env::var_os("HOME") {
        let home = PathBuf::from(home);
        push(home.join(".local/share/icons"));
        push(home.join(".icons"));
    }
    if let Some(data_home) = std::env::var_os("XDG_DATA_HOME") {
        push(PathBuf::from(data_home).join("icons"));
    }
    if let Some(dirs) = std::env::var_os("XDG_DATA_DIRS") {
        for dir in std::env::split_paths(&dirs) {
            push(dir.join("icons"));
        }
    } else {
        push(PathBuf::from("/usr/local/share/icons"));
        push(PathBuf::from("/usr/share/icons"));
    }
    if let Some(custom) = std::env::var_os("KANI_ICON_THEME_PATH") {
        for dir in std::env::split_paths(&custom) {
            push(dir);
        }
    }
    paths
}

/// Clipboard selection targeted by a runtime protocol action/event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ClipboardSelection {
    Clipboard,
    Primary,
}

impl ClipboardSelection {
    pub fn label(self) -> &'static str {
        match self {
            ClipboardSelection::Clipboard => "clipboard",
            ClipboardSelection::Primary => "primary",
        }
    }
}

/// Protocol action emitted by QML runtime hooks and routed by the host into
/// live `kani-wayland` client objects (or the headless protocol contract).
#[derive(Debug, Clone, PartialEq)]
pub enum WaylandProtocolAction {
    ClipboardCopy {
        text: String,
        selection: ClipboardSelection,
    },
    ClipboardClear {
        selection: ClipboardSelection,
    },
    ClipboardReceive {
        selection: ClipboardSelection,
    },
    ClipboardHistoryClear,
    TextInputEnable {
        surrounding: Option<String>,
        cursor: u32,
        anchor: u32,
        cursor_rect: Option<[f64; 4]>,
        hint: u32,
        purpose: u32,
    },
    TextInputUpdate {
        surrounding: Option<String>,
        cursor: u32,
        anchor: u32,
        cursor_rect: Option<[f64; 4]>,
        hint: u32,
        purpose: u32,
    },
    TextInputDisable,
    TextInputCommit,
    InputMethodPreedit {
        text: String,
        cursor_begin: u32,
        cursor_end: u32,
    },
    InputMethodCommit {
        text: String,
    },
    InputMethodDeleteSurrounding {
        before: u32,
        after: u32,
    },
    SessionLock {
        locked: bool,
        outputs: Vec<String>,
    },
    SessionUnlock,
    SessionLockSurface {
        object: u64,
        output: Option<String>,
        width: u32,
        height: u32,
        configured: bool,
        active: bool,
    },
    ScreencopyRequest {
        object: u64,
        target: Option<String>,
        live: bool,
        paint_cursor: bool,
        width: Option<u32>,
        height: Option<u32>,
    },
    ScreencopyStop {
        object: u64,
    },
    IdleInhibit {
        object: u64,
        surface: Option<u64>,
        active: bool,
        reason: Option<String>,
    },
    IdleMonitor {
        object: u64,
        timeout_ms: u64,
        enabled: bool,
    },
    IdleMonitorDestroy {
        object: u64,
    },
    ShortcutInhibit {
        object: u64,
        surface: Option<u64>,
        active: bool,
    },
    BackgroundEffect {
        object: u64,
        surface: Option<u64>,
        enabled: bool,
        blur_rects: Vec<[f64; 4]>,
    },
    BackgroundEffectDestroyed {
        object: u64,
    },
    ScreenCorner {
        object: u64,
        corner: String,
        size: u32,
        radius: u32,
        active: bool,
    },
    GlobalShortcutBind {
        object: u64,
        name: String,
        description: String,
        trigger: String,
    },
    GlobalShortcutUnbind {
        object: u64,
        name: String,
    },
    GlobalShortcutState {
        object: u64,
        name: String,
        pressed: bool,
    },
    ToplevelActivate {
        object: u64,
        title: String,
        app_id: String,
    },
    ToplevelClose {
        object: u64,
        title: String,
        app_id: String,
    },
    WindowSetActivate {
        object: u64,
        id: String,
    },
    WindowSetDeactivate {
        object: u64,
        id: String,
    },
}

/// Protocol event delivered from the host/client back into QML runtime
/// properties and signals. An `object` id of `0` broadcasts to every matching
/// QML object.
#[derive(Debug, Clone, PartialEq)]
pub enum WaylandProtocolEvent {
    Clipboard {
        selection: ClipboardSelection,
        text: String,
        mime_types: Vec<String>,
        history: Vec<String>,
    },
    ClipboardCleared {
        selection: ClipboardSelection,
    },
    ClipboardHistory {
        entries: Vec<String>,
    },
    TextInput {
        enabled: bool,
        preedit: Option<String>,
        commit: Option<String>,
        delete: Option<(u32, u32)>,
        surrounding_text: Option<String>,
    },
    InputMethod {
        active: bool,
        unavailable: bool,
        preedit: Option<String>,
    },
    SessionLock {
        locked: bool,
        secure: bool,
        phase: String,
        serial: Option<u32>,
    },
    SessionLockSurface {
        object: u64,
        width: u32,
        height: u32,
        configured: bool,
        visible: bool,
    },
    ScreencopyFrame {
        object: u64,
        width: u32,
        height: u32,
        has_content: bool,
        stopped: bool,
    },
    IdleMonitor {
        object: u64,
        idle: bool,
    },
    IdleInhibitor {
        object: u64,
        active: bool,
    },
    ShortcutInhibitor {
        object: u64,
        active: bool,
    },
    BackgroundEffect {
        object: u64,
        active: bool,
    },
    GlobalShortcut {
        object: u64,
        name: String,
        pressed: bool,
        phase: String,
    },
    Toplevel {
        object: u64,
        title: String,
        app_id: String,
        activated: bool,
        visible: bool,
    },
}

/// Shared runtime state for live Wayland protocol action routing and events.
#[derive(Debug, Clone, Default)]
pub struct WaylandProtocolBackend {
    pub actions: Vec<WaylandProtocolAction>,
    pub syncing: bool,
    pub locked: bool,
    pub secure: bool,
    pub lock_serial: Option<u32>,
    pub lock_phase: String,
    pub text_input_enabled: bool,
    pub text_input_preedit: Option<String>,
    pub text_input_committed: Vec<String>,
    pub input_method_active: bool,
    pub input_method_unavailable: bool,
    pub active_idle_inhibitors: Vec<u64>,
    pub active_shortcut_inhibitors: Vec<u64>,
    pub active_screencopy: Vec<u64>,
    pub last_clipboard_text: String,
    pub last_selection_text: String,
    pub last_clipboard_action: Option<(String, ClipboardSelection)>,
    pub last_history_count: usize,
    pub last_lock_action: Option<bool>,
    pub last_lock_outputs: Vec<String>,
    pub last_idle_action: Vec<(u64, bool)>,
    pub last_shortcut_action: Vec<(u64, bool)>,
    pub last_corner_actions: std::collections::BTreeMap<u64, (String, u32, u32, bool)>,
    pub last_global_shortcuts: std::collections::BTreeMap<u64, (String, String, String, bool)>,
    pub last_effects: std::collections::BTreeMap<u64, (Option<u64>, bool, Vec<[f64; 4]>)>,
    pub last_monitors: std::collections::BTreeMap<u64, (u64, bool)>,
    pub last_screencopy: std::collections::BTreeMap<u64, bool>,
}

impl WaylandProtocolBackend {
    pub fn push(&mut self, action: WaylandProtocolAction) {
        self.actions.push(action);
    }

    pub fn take_actions(&mut self) -> Vec<WaylandProtocolAction> {
        std::mem::take(&mut self.actions)
    }
}

/// Mutable native state shared with QML object hooks.
pub(crate) struct RuntimeState {
    pub config: RuntimeConfig,
    pub screens: Vec<Screen>,
    pub clipboard: String,
    pub clipboard_history: Vec<String>,
    pub exec_log: Vec<Vec<String>>,
    pub process_log: Vec<Vec<String>>,
    pub files: BTreeMap<String, Vec<u8>>,
    /// Fonts loaded by QML `FontLoader` objects, keyed by resolved source.
    pub fonts: BTreeMap<String, LoadedFont>,
    pub raw_levels: HashMap<ObjectId, kani_shell::io::RawLevelSource>,
    pub variants: HashMap<ObjectId, VariantNativeState>,
    pub media: HashMap<ObjectId, MediaEntry>,
    pub media_last_clock_ms: f64,
    pub media_has_clock: bool,
    pub services: crate::services::ServiceRuntimeState,
    pub dialogs: DialogState,
    pub wayland_protocol: WaylandProtocolBackend,
    /// Reload lifecycle shared with the QML `Quickshell` singleton.
    pub managed_reload: bool,
    pub reload_pending: bool,
    pub reload_request_count: u64,
    pub reload_completed_count: u64,
    pub reload_failed_count: u64,
    pub last_reload_error: String,
    pub inhibit_reload_popup: bool,
    pub watch_files: bool,
    pub watch_files_explicit: bool,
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
        let screens = config.screens.clone().unwrap_or_else(default_screens);
        let clipboard = config.clipboard_text.clone();
        let files = config
            .files
            .iter()
            .map(|(path, text)| (path.clone(), text.as_bytes().to_vec()))
            .collect();
        let dialogs = DialogState::from_backend(&config.dialog_backend);
        let managed_reload = config.managed_reload;
        Self {
            config,
            screens,
            clipboard,
            clipboard_history: Vec::new(),
            exec_log: Vec::new(),
            process_log: Vec::new(),
            files,
            fonts: BTreeMap::new(),
            raw_levels: HashMap::new(),
            variants: HashMap::new(),
            media: HashMap::new(),
            media_last_clock_ms: 0.0,
            media_has_clock: false,
            services: crate::services::ServiceRuntimeState::default(),
            dialogs,
            wayland_protocol: WaylandProtocolBackend::default(),
            managed_reload,
            reload_pending: false,
            reload_request_count: 0,
            reload_completed_count: 0,
            reload_failed_count: 0,
            last_reload_error: String::new(),
            inhibit_reload_popup: false,
            watch_files: true,
            watch_files_explicit: false,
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

// ===========================================================================
// QML media pipeline (MediaPlayer / Video / VideoOutput / VideoFrameRelay /
// AnimatedImage). Decoding uses the FFmpeg CLI contract (same probe/decode
// arguments as kani-media) so QML objects work without linking FFmpeg or Qt.
// ===========================================================================

/// Decoded live video frame placed in the cross-crate frame registry. The
/// engine bridge reads this by slot id to build renderable video nodes.
#[derive(Debug, Clone)]
pub struct LiveVideoFrame {
    pub width: u32,
    pub height: u32,
    /// `Arc`-shared so publishing the same frame to relay/output slots
    /// and handing it to the scene bridge never copies the pixels.
    pub rgba: Arc<[u8]>,
    pub sequence: u64,
}

impl LiveVideoFrame {
    pub fn new(width: u32, height: u32, rgba: Vec<u8>, sequence: u64) -> Self {
        Self {
            width,
            height,
            rgba: Arc::from(rgba.into_boxed_slice()),
            sequence,
        }
    }

    /// Shared pixel handle (cheap — no copy).
    pub fn pixels(&self) -> Arc<[u8]> {
        self.rgba.clone()
    }
}

static NEXT_FRAME_SLOT: AtomicU64 = AtomicU64::new(1);
static LIVE_FRAMES: OnceLock<Mutex<HashMap<u64, Arc<LiveVideoFrame>>>> = OnceLock::new();

fn frame_registry() -> &'static Mutex<HashMap<u64, Arc<LiveVideoFrame>>> {
    LIVE_FRAMES.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Allocates a globally unique frame slot id for a QML media object.
pub fn alloc_live_frame_slot() -> u64 {
    NEXT_FRAME_SLOT.fetch_add(1, Ordering::Relaxed).max(1)
}

/// Publishes a decoded frame in a slot (replacing the previous one).
pub fn store_live_frame(slot: u64, frame: Arc<LiveVideoFrame>) {
    if slot == 0 {
        return;
    }
    if let Ok(mut map) = frame_registry().lock() {
        map.insert(slot, frame);
    }
}

/// Reads the current frame for a slot.
pub fn live_frame(slot: u64) -> Option<Arc<LiveVideoFrame>> {
    if slot == 0 {
        return None;
    }
    frame_registry().lock().ok()?.get(&slot).cloned()
}

/// Removes a slot from the registry (called on object destruction/reload).
pub fn clear_live_frame_slot(slot: u64) {
    if slot == 0 {
        return;
    }
    if let Ok(mut map) = frame_registry().lock() {
        map.remove(&slot);
    }
}

#[derive(Debug, Clone, Default)]
struct MeasuredMediaInfo {
    duration_ms: Option<u64>,
    width: u32,
    height: u32,
    has_video: bool,
    has_audio: bool,
    frame_ms: Option<f64>,
}

struct FileDecoder {
    child: Child,
    stdout: ChildStdout,
    stderr: Arc<Mutex<String>>,
    stderr_join: Option<JoinHandle<()>>,
    next_pos_ms: f64,
}

impl std::fmt::Debug for FileDecoder {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FileDecoder")
            .field("next_pos_ms", &self.next_pos_ms)
            .finish()
    }
}

impl Drop for FileDecoder {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(join) = self.stderr_join.take() {
            let _ = join.join();
        }
    }
}

#[derive(Debug)]
struct FileMedia {
    input: String,
    info: MeasuredMediaInfo,
    static_media: bool,
    decoder: Option<FileDecoder>,
    static_frame: Option<LiveVideoFrame>,
}

#[derive(Debug)]
enum LoadedMedia {
    Test(kani_shell::media::TestMediaBackend),
    File(FileMedia),
}

fn normalize_media_source(source: &str, base_dir: Option<&Path>) -> Option<String> {
    let trimmed = source.trim();
    if trimmed.is_empty() {
        return None;
    }
    if trimmed.starts_with("test://") {
        return Some(trimmed.to_string());
    }
    let raw = trimmed.strip_prefix("file://").unwrap_or(trimmed);
    if raw.is_empty() {
        return None;
    }
    let mut path = PathBuf::from(raw);
    if !path.is_absolute() {
        if let Some(base) = base_dir {
            path = base.join(path);
        }
    }
    let mut input = path.to_string_lossy().to_string();
    if input.starts_with('-') {
        input = format!("./{input}");
    }
    Some(input)
}

fn parse_probe_flat_value(raw: &str) -> String {
    let raw = raw.trim();
    if raw.len() >= 2 && raw.starts_with('"') && raw.ends_with('"') {
        let inner = &raw[1..raw.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(ch) = chars.next() {
            if ch == '\\' {
                match chars.next() {
                    Some('n') => out.push('\n'),
                    Some('r') => out.push('\r'),
                    Some('t') => out.push('\t'),
                    Some(other) => out.push(other),
                    None => out.push('\\'),
                }
            } else {
                out.push(ch);
            }
        }
        out
    } else {
        raw.to_string()
    }
}

fn parse_probe_seconds_ms(raw: &str) -> Option<u64> {
    let raw = raw.trim();
    if raw.is_empty() || raw == "N/A" {
        return None;
    }
    let seconds: f64 = raw.parse().ok()?;
    if !seconds.is_finite() || seconds <= 0.0 {
        return None;
    }
    let ms = (seconds * 1000.0).round() as u64;
    (ms > 0).then_some(ms)
}

fn parse_probe_flat(text: &str) -> Option<MeasuredMediaInfo> {
    fn parse_rate(raw: &str) -> Option<f64> {
        let raw = raw.trim().trim_matches('"');
        if raw.is_empty() {
            return None;
        }
        let value = if let Some((num, den)) = raw.split_once('/') {
            let num: f64 = num.parse().ok()?;
            let den: f64 = den.parse().ok()?;
            if den <= 0.0 {
                return None;
            }
            num / den
        } else {
            raw.parse().ok()?
        };
        (value.is_finite() && value > 0.0).then_some(value)
    }
    #[derive(Default)]
    struct Stream {
        codec_type: String,
        width: u32,
        height: u32,
        duration_ms: Option<u64>,
        attached_pic: bool,
        title: Option<String>,
        fps: Option<f64>,
    }
    let mut streams: BTreeMap<u32, Stream> = BTreeMap::new();
    let mut format_duration = None;
    let mut format_title = None;
    let mut saw_media = false;
    for line in text.lines() {
        let line = line.trim();
        let Some((key, raw)) = line.split_once('=') else {
            continue;
        };
        let value = parse_probe_flat_value(raw);
        if let Some(rest) = key.strip_prefix("streams.stream.") {
            let Some((index, field)) = rest.split_once('.') else {
                continue;
            };
            let Ok(index) = index.parse::<u32>() else {
                continue;
            };
            let stream = streams.entry(index).or_default();
            match field.to_ascii_lowercase().as_str() {
                "codec_type" => stream.codec_type = value,
                "width" => stream.width = value.parse().unwrap_or(0),
                "height" => stream.height = value.parse().unwrap_or(0),
                "duration" => stream.duration_ms = parse_probe_seconds_ms(&value),
                "disposition.attached_pic" => stream.attached_pic = value.trim() == "1",
                "avg_frame_rate" | "r_frame_rate" => {
                    if stream.fps.is_none() {
                        stream.fps = parse_rate(&value);
                    }
                }
                "tags.title" => {
                    if !value.is_empty() {
                        stream.title = Some(value);
                    }
                }
                _ => {}
            }
            saw_media = true;
        } else if let Some(field) = key.strip_prefix("format.") {
            match field.to_ascii_lowercase().as_str() {
                "duration" => format_duration = parse_probe_seconds_ms(&value),
                "tags.title" => {
                    if !value.is_empty() {
                        format_title = Some(value);
                    }
                }
                "filename" => {}
                _ => saw_media = true,
            }
        }
    }
    if !saw_media {
        return None;
    }
    let video = streams
        .values()
        .find(|s| s.codec_type == "video" && !s.attached_pic && s.width > 0 && s.height > 0)
        .or_else(|| {
            streams
                .values()
                .find(|s| s.codec_type == "video" && s.width > 0 && s.height > 0)
        });
    let (width, height) = video.map_or((0, 0), |s| (s.width, s.height));
    let has_video = video.is_some();
    let has_audio = streams.values().any(|s| s.codec_type == "audio");
    let duration_ms = format_duration
        .or_else(|| video.and_then(|s| s.duration_ms))
        .or_else(|| streams.values().find_map(|s| s.duration_ms));
    let _ = format_title;
    let frame_ms = video
        .and_then(|stream| stream.fps)
        .filter(|fps| fps.is_finite() && *fps > 0.0)
        .map(|fps| 1000.0 / fps);
    Some(MeasuredMediaInfo {
        duration_ms,
        width,
        height,
        has_video,
        has_audio,
        frame_ms,
    })
}

fn probe_media_file(input: &str) -> Result<MeasuredMediaInfo, String> {
    let output = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-show_format",
            "-show_streams",
            "-of",
            "flat",
        ])
        .arg(input)
        .stdin(Stdio::null())
        .output()
        .map_err(|err| format!("failed to run ffprobe: {err}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("ffprobe failed for '{input}': {}", stderr.trim()));
    }
    let text = String::from_utf8_lossy(&output.stdout);
    parse_probe_flat(&text).ok_or_else(|| format!("ffprobe returned no media info for '{input}'"))
}

fn load_media_source(
    source: &str,
    base_dir: Option<&Path>,
) -> Result<(LoadedMedia, MeasuredMediaInfo), String> {
    let input =
        normalize_media_source(source, base_dir).ok_or_else(|| "empty media source".to_string())?;
    if input.starts_with("test://") {
        let mut backend = kani_shell::media::TestMediaBackend::default();
        let info = backend.load(&input).map_err(|err| err.to_string())?;
        let measured = MeasuredMediaInfo {
            duration_ms: info.duration_ms,
            width: info.width,
            height: info.height,
            has_video: info.has_video,
            has_audio: info.has_audio,
            frame_ms: None,
        };
        return Ok((LoadedMedia::Test(backend), measured));
    }
    let info = probe_media_file(&input)?;
    let static_media = info.duration_ms.is_none();
    let media = FileMedia {
        input,
        info: info.clone(),
        static_media,
        decoder: None,
        static_frame: None,
    };
    Ok((LoadedMedia::File(media), info))
}

fn decode_ffmpeg_frame(
    media: &FileMedia,
    position_ms: u64,
    frame_index: Option<u32>,
) -> Result<LiveVideoFrame, String> {
    if !media.info.has_video || media.info.width == 0 || media.info.height == 0 {
        return Err("source has no video stream".into());
    }
    let expected = (media.info.width as u64)
        .checked_mul(media.info.height as u64)
        .and_then(|p| p.checked_mul(4))
        .ok_or_else(|| "frame dimensions overflow".to_string())?;
    if expected == 0 || expected > 512 * 1024 * 1024 {
        return Err("invalid frame dimensions".into());
    }
    let mut command = Command::new("ffmpeg");
    command.args(["-hide_banner", "-loglevel", "error", "-nostdin"]);
    if frame_index.is_none() && !media.static_media && position_ms > 0 {
        let secs = position_ms / 1000;
        let ms = position_ms % 1000;
        command.args(["-ss", &format!("{secs}.{ms:03}")]);
    }
    command.args(["-noautorotate", "-i", &media.input]);
    if let Some(index) = frame_index {
        if !media.static_media {
            let filter = format!("select=eq(n\\,{index})");
            command.args(["-vf", &filter, "-vsync", "0"]);
        }
    }
    command.args([
        "-frames:v",
        "1",
        "-an",
        "-sn",
        "-dn",
        "-f",
        "rawvideo",
        "-pix_fmt",
        "rgba",
        "pipe:1",
    ]);
    let output = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|err| format!("failed to spawn ffmpeg: {err}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(format!("ffmpeg failed: {}", stderr.trim()));
    }
    if output.stdout.len() as u64 != expected {
        return Err(format!(
            "ffmpeg produced {} bytes, expected {expected}",
            output.stdout.len()
        ));
    }
    Ok(LiveVideoFrame {
        width: media.info.width,
        height: media.info.height,
        rgba: Arc::from(output.stdout.into_boxed_slice()),
        sequence: 0,
    })
}

fn drain_file_stderr(stderr: &mut std::process::ChildStderr, buf: Arc<Mutex<String>>) {
    let mut chunk = [0u8; 4096];
    loop {
        match stderr.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                if let Ok(mut text) = buf.lock() {
                    if text.len() < 16 * 1024 {
                        text.push_str(&String::from_utf8_lossy(&chunk[..n]));
                    }
                }
            }
            Err(_) => break,
        }
    }
}

impl FileMedia {
    fn spawn_decoder(&self, start_ms: u64) -> Result<FileDecoder, String> {
        let mut command = Command::new("ffmpeg");
        command.args(["-hide_banner", "-loglevel", "error", "-nostdin"]);
        if start_ms > 0 {
            let secs = start_ms / 1000;
            let ms = start_ms % 1000;
            command.args(["-ss", &format!("{secs}.{ms:03}")]);
        }
        command.args(["-noautorotate", "-i", &self.input]);
        command.args([
            "-an",
            "-sn",
            "-dn",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgba",
            "-flush_packets",
            "1",
            "pipe:1",
        ]);
        command
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command
            .spawn()
            .map_err(|err| format!("failed to spawn ffmpeg: {err}"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "ffmpeg stdout pipe unavailable".to_string())?;
        let stderr_buf = Arc::new(Mutex::new(String::new()));
        let stderr_join = child.stderr.take().and_then(|mut stderr| {
            let buf = Arc::clone(&stderr_buf);
            std::thread::Builder::new()
                .name("kani-runtime-ffmpeg-stderr".into())
                .spawn(move || drain_file_stderr(&mut stderr, buf))
                .ok()
        });
        Ok(FileDecoder {
            child,
            stdout,
            stderr: stderr_buf,
            stderr_join,
            next_pos_ms: start_ms as f64,
        })
    }

    fn decode_persistent(&mut self, position_ms: u64) -> Result<LiveVideoFrame, String> {
        if self.static_media {
            if let Some(frame) = &self.static_frame {
                return Ok(frame.clone());
            }
            let frame = decode_ffmpeg_frame(self, 0, None)?;
            self.static_frame = Some(frame.clone());
            return Ok(frame);
        }
        let frame_ms = self.info.frame_ms.unwrap_or(0.0);
        if !(frame_ms > 0.0) {
            return decode_ffmpeg_frame(self, position_ms, None);
        }
        let expected = (self.info.width as usize)
            .checked_mul(self.info.height as usize)
            .and_then(|p| p.checked_mul(4))
            .ok_or_else(|| "frame dimensions overflow".to_string())?;
        if expected == 0 || expected > 512 * 1024 * 1024 {
            return Err("invalid frame dimensions".into());
        }
        let read = |decoder: &mut FileDecoder| -> std::io::Result<Vec<u8>> {
            let mut pixels = vec![0u8; expected];
            decoder.stdout.read_exact(&mut pixels)?;
            Ok(pixels)
        };
        let exited = self
            .decoder
            .as_mut()
            .and_then(|d| d.child.try_wait().ok())
            .map(|status| status.is_some())
            .unwrap_or(false);
        if exited {
            self.decoder = None;
        }
        if let Some(decoder) = self.decoder.as_mut() {
            let delta = position_ms as f64 - decoder.next_pos_ms;
            if delta >= -1.0 && delta <= frame_ms * 120.0 {
                let steps = if delta <= 0.0 {
                    0usize
                } else {
                    (delta / frame_ms).floor() as usize
                };
                let mut failed = false;
                for _ in 0..steps {
                    if read(decoder).is_err() {
                        failed = true;
                        break;
                    }
                }
                if !failed {
                    match read(decoder) {
                        Ok(pixels) => {
                            decoder.next_pos_ms += (steps as f64 + 1.0) * frame_ms;
                            return Ok(LiveVideoFrame {
                                width: self.info.width,
                                height: self.info.height,
                                rgba: Arc::from(pixels.into_boxed_slice()),
                                sequence: 0,
                            });
                        }
                        Err(_) => failed = true,
                    }
                }
                let _ = failed;
            }
        }
        self.decoder = None;
        let mut decoder = self.spawn_decoder(position_ms)?;
        let pixels = match read(&mut decoder) {
            Ok(pixels) => pixels,
            Err(err) => {
                let stderr = decoder
                    .stderr
                    .lock()
                    .map(|text| text.clone())
                    .unwrap_or_default();
                self.decoder = None;
                return Err(format!(
                    "failed to read ffmpeg frame: {err}{}",
                    if stderr.trim().is_empty() {
                        String::new()
                    } else {
                        format!(" ({})", stderr.trim())
                    }
                ));
            }
        };
        decoder.next_pos_ms = position_ms as f64 + frame_ms;
        self.decoder = Some(decoder);
        Ok(LiveVideoFrame {
            width: self.info.width,
            height: self.info.height,
            rgba: Arc::from(pixels.into_boxed_slice()),
            sequence: 0,
        })
    }
}

impl LoadedMedia {
    fn decode_at(&mut self, position_ms: u64) -> Result<LiveVideoFrame, String> {
        match self {
            LoadedMedia::Test(backend) => {
                let frame = kani_shell::media::VideoFrameSource::frame_at(backend, position_ms)
                    .map_err(|err| err.to_string())?;
                Ok(LiveVideoFrame {
                    width: frame.width,
                    height: frame.height,
                    rgba: Arc::from(frame.pixels.into_boxed_slice()),
                    sequence: 0,
                })
            }
            LoadedMedia::File(file) => file.decode_persistent(position_ms),
        }
    }

    fn decode_index(&mut self, index: u32, position_ms: u64) -> Result<LiveVideoFrame, String> {
        match self {
            LoadedMedia::Test(backend) => {
                let frame = kani_shell::media::VideoFrameSource::frame_at(backend, position_ms)
                    .map_err(|err| err.to_string())?;
                Ok(LiveVideoFrame {
                    width: frame.width,
                    height: frame.height,
                    rgba: Arc::from(frame.pixels.into_boxed_slice()),
                    sequence: 0,
                })
            }
            LoadedMedia::File(file) => decode_ffmpeg_frame(file, position_ms, Some(index)),
        }
    }
}

/// Probes frame delays for animated images/video via ffprobe's frame list.
/// Falls back to a uniform split of the probed duration.
fn probe_frame_delays(input: &str, duration_ms: Option<u64>) -> Vec<u64> {
    let mut pts = Vec::new();
    let mut durs = Vec::new();
    if let Ok(output) = Command::new("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "v:0",
            "-show_entries",
            "frame=pts_time,duration_time",
            "-of",
            "csv=p=0",
            input,
        ])
        .stdin(Stdio::null())
        .output()
    {
        if output.status.success() {
            let text = String::from_utf8_lossy(&output.stdout);
            for line in text.lines() {
                let mut fields = line.trim().split(',');
                let p = fields
                    .next()
                    .and_then(|v| v.trim().parse::<f64>().ok())
                    .filter(|v| v.is_finite() && *v >= 0.0);
                let d = fields
                    .next()
                    .and_then(|v| v.trim().parse::<f64>().ok())
                    .filter(|v| v.is_finite() && *v >= 0.0);
                if let Some(p) = p {
                    pts.push((p * 1000.0).round() as u64);
                }
                durs.push(d.map(|v| (v * 1000.0).round() as u64));
            }
        }
    }
    let count = pts.len().max(durs.len());
    if count == 0 {
        return match duration_ms {
            Some(total) if total > 0 => vec![total],
            _ => Vec::new(),
        };
    }
    let mut delays = Vec::with_capacity(count);
    for i in 0..count {
        let mut delay = durs.get(i).and_then(|d| *d).unwrap_or(0);
        if delay == 0 {
            if let (Some(a), Some(b)) = (pts.get(i), pts.get(i + 1)) {
                if b > a {
                    delay = b - a;
                }
            }
        }
        if delay == 0 {
            delay = durs
                .iter()
                .rev()
                .find_map(|d| d.filter(|v| *v > 0))
                .unwrap_or(0);
        }
        delays.push(delay);
    }
    if delays.iter().all(|d| *d == 0) {
        if let Some(total) = duration_ms.filter(|t| *t > 0) {
            let each = (total / count as u64).max(1);
            return vec![each; count];
        }
        return vec![100; count];
    }
    for d in &mut delays {
        if *d == 0 {
            *d = 100;
        }
    }
    delays
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PlaybackPhase {
    Stopped,
    Playing,
    Paused,
    Ended,
}

impl PlaybackPhase {
    fn qml_state(self) -> f64 {
        match self {
            PlaybackPhase::Playing => 1.0,
            PlaybackPhase::Paused => 2.0,
            PlaybackPhase::Stopped | PlaybackPhase::Ended => 0.0,
        }
    }
}

pub(crate) struct PlayerState {
    pub(crate) source: String,
    media: Option<LoadedMedia>,
    pub(crate) position_ms: u64,
    pub(crate) duration_ms: Option<u64>,
    pub(crate) phase: PlaybackPhase,
    pub(crate) loops: i64,
    pub(crate) loop_count: i64,
    pub(crate) volume: f32,
    pub(crate) muted: bool,
    pub(crate) playback_rate: f64,
    pub(crate) auto_play: bool,
    pub(crate) has_video: bool,
    pub(crate) has_audio: bool,
    pub(crate) media_status: i64,
    pub(crate) status: i64,
    pub(crate) error: i64,
    pub(crate) error_string: String,
    pub(crate) frame_slot: u64,
    pub(crate) frame_seq: u64,
    pub(crate) frame_width: u32,
    pub(crate) frame_height: u32,
    frame_ms: Option<f64>,
    last_decoded_position: Option<u64>,
    pub(crate) video_output: Option<ObjectId>,
}

impl PlayerState {
    pub(crate) fn new() -> Self {
        Self {
            source: String::new(),
            media: None,
            position_ms: 0,
            duration_ms: None,
            phase: PlaybackPhase::Stopped,
            loops: 1,
            loop_count: 0,
            volume: 1.0,
            muted: false,
            playback_rate: 1.0,
            auto_play: false,
            has_video: false,
            has_audio: false,
            media_status: 0,
            status: 0,
            error: 0,
            error_string: String::new(),
            frame_slot: 0,
            frame_seq: 0,
            frame_width: 0,
            frame_height: 0,
            frame_ms: None,
            last_decoded_position: None,
            video_output: None,
        }
    }

    pub(crate) fn load(
        &mut self,
        source: &str,
        base_dir: Option<&Path>,
    ) -> Vec<(String, QmlValue)> {
        self.source = source.to_string();
        self.media = None;
        self.position_ms = 0;
        self.duration_ms = None;
        self.phase = PlaybackPhase::Stopped;
        self.loop_count = 0;
        self.has_video = false;
        self.has_audio = false;
        self.error = 0;
        self.error_string.clear();
        self.frame_width = 0;
        self.frame_height = 0;
        self.frame_ms = None;
        self.last_decoded_position = None;
        clear_live_frame_slot(self.frame_slot);
        self.media_status = 1; // LoadingMedia
        let mut props: Vec<(String, QmlValue)> = vec![
            ("position".into(), QmlValue::Number(0.0)),
            ("duration".into(), QmlValue::Number(0.0)),
            ("playbackState".into(), QmlValue::Number(0.0)),
            ("playing".into(), QmlValue::Bool(false)),
            ("paused".into(), QmlValue::Bool(false)),
            ("hasVideo".into(), QmlValue::Bool(false)),
            ("hasAudio".into(), QmlValue::Bool(false)),
            ("mediaStatus".into(), QmlValue::Number(1.0)),
            ("status".into(), QmlValue::Number(1.0)),
            ("loopCount".into(), QmlValue::Number(0.0)),
            ("error".into(), QmlValue::Number(0.0)),
            ("errorString".into(), QmlValue::String(String::new())),
        ];
        if source.trim().is_empty() {
            self.media_status = 0;
            self.status = 0;
            props.push(("mediaStatus".into(), QmlValue::Number(0.0)));
            props.push(("status".into(), QmlValue::Number(0.0)));
            return props;
        }
        match load_media_source(source, base_dir) {
            Ok((media, info)) => {
                self.duration_ms = info.duration_ms;
                self.has_video = info.has_video && info.width > 0 && info.height > 0;
                self.has_audio = info.has_audio;
                self.frame_width = info.width;
                self.frame_height = info.height;
                self.frame_ms = info.frame_ms;
                self.media = Some(media);
                self.media_status = 2; // LoadedMedia
                self.status = 2;
                props.push((
                    "duration".into(),
                    QmlValue::Number(self.duration_ms.unwrap_or(0) as f64),
                ));
                props.push(("hasVideo".into(), QmlValue::Bool(self.has_video)));
                props.push(("hasAudio".into(), QmlValue::Bool(self.has_audio)));
                props.push(("mediaStatus".into(), QmlValue::Number(2.0)));
                props.push(("status".into(), QmlValue::Number(2.0)));
                if self.has_video {
                    let _ = self.decode_current();
                }
                if self.auto_play {
                    self.phase = PlaybackPhase::Playing;
                    props.push(("playbackState".into(), QmlValue::Number(1.0)));
                    props.push(("playing".into(), QmlValue::Bool(true)));
                }
            }
            Err(err) => {
                self.media_status = 7; // InvalidMedia
                self.status = 3; // Error
                self.error = 1; // ResourceError
                self.error_string = err;
                props.push(("mediaStatus".into(), QmlValue::Number(7.0)));
                props.push(("status".into(), QmlValue::Number(3.0)));
                props.push(("error".into(), QmlValue::Number(1.0)));
                props.push((
                    "errorString".into(),
                    QmlValue::String(self.error_string.clone()),
                ));
            }
        }
        props
    }

    pub(crate) fn is_loaded(&self) -> bool {
        self.media.is_some()
    }

    fn decode_current(&mut self) -> Option<LiveVideoFrame> {
        if self.last_decoded_position == Some(self.position_ms) {
            return None;
        }
        let pos = self.position_ms;
        if let (Some(last), Some(frame_ms)) = (self.last_decoded_position, self.frame_ms) {
            if frame_ms > 0.0 && (last as f64 / frame_ms).floor() == (pos as f64 / frame_ms).floor()
            {
                self.last_decoded_position = Some(pos);
                return None;
            }
        }
        let frame = match self.media.as_mut() {
            Some(media) => match media.decode_at(pos) {
                Ok(frame) => frame,
                Err(err) => {
                    self.error = 1;
                    self.error_string = err;
                    return None;
                }
            },
            None => return None,
        };
        self.last_decoded_position = Some(pos);
        self.frame_seq = self.frame_seq.wrapping_add(1).max(1);
        let mut frame = frame;
        frame.sequence = self.frame_seq;
        self.frame_width = frame.width;
        self.frame_height = frame.height;
        if self.frame_slot != 0 {
            store_live_frame(self.frame_slot, Arc::new(frame.clone()));
        }
        Some(frame)
    }

    fn set_phase(&mut self, phase: PlaybackPhase, props: &mut Vec<(String, QmlValue)>) {
        if self.phase != phase {
            self.phase = phase;
            props.push(("playbackState".into(), QmlValue::Number(phase.qml_state())));
            props.push((
                "playing".into(),
                QmlValue::Bool(phase == PlaybackPhase::Playing),
            ));
            props.push((
                "paused".into(),
                QmlValue::Bool(phase == PlaybackPhase::Paused),
            ));
        }
    }

    pub(crate) fn play(&mut self) -> Vec<(String, QmlValue)> {
        let mut props = Vec::new();
        if self.media.is_none() {
            return props;
        }
        if self.phase == PlaybackPhase::Playing {
            return props;
        }
        if self.phase == PlaybackPhase::Ended
            || self
                .duration_ms
                .is_some_and(|duration| duration > 0 && self.position_ms >= duration)
        {
            self.position_ms = 0;
            self.loop_count = 0;
            self.last_decoded_position = None;
            props.push(("position".into(), QmlValue::Number(0.0)));
            props.push(("loopCount".into(), QmlValue::Number(0.0)));
        }
        if self.media_status == 6 {
            self.media_status = 2;
            props.push(("mediaStatus".into(), QmlValue::Number(2.0)));
        }
        self.set_phase(PlaybackPhase::Playing, &mut props);
        props
    }

    pub(crate) fn pause(&mut self) -> Vec<(String, QmlValue)> {
        let mut props = Vec::new();
        if self.phase == PlaybackPhase::Playing {
            self.set_phase(PlaybackPhase::Paused, &mut props);
        }
        props
    }

    pub(crate) fn stop(&mut self) -> Vec<(String, QmlValue)> {
        let mut props = Vec::new();
        if self.media.is_none() {
            return props;
        }
        self.position_ms = 0;
        self.loop_count = 0;
        self.last_decoded_position = None;
        if self.media_status == 6 {
            self.media_status = 2;
            props.push(("mediaStatus".into(), QmlValue::Number(2.0)));
        }
        props.push(("position".into(), QmlValue::Number(0.0)));
        props.push(("loopCount".into(), QmlValue::Number(0.0)));
        self.set_phase(PlaybackPhase::Stopped, &mut props);
        if self.has_video {
            let _ = self.decode_current();
        }
        props
    }

    pub(crate) fn set_position(&mut self, position_ms: u64) -> Vec<(String, QmlValue)> {
        let mut props = Vec::new();
        if self.media.is_none() {
            return props;
        }
        let target = self
            .duration_ms
            .map_or(position_ms, |duration| position_ms.min(duration));
        self.position_ms = target;
        self.last_decoded_position = None;
        if self.phase == PlaybackPhase::Ended {
            self.set_phase(PlaybackPhase::Paused, &mut props);
        }
        if self.media_status == 6 {
            self.media_status = 2;
            props.push(("mediaStatus".into(), QmlValue::Number(2.0)));
        }
        props.push(("position".into(), QmlValue::Number(target as f64)));
        if self.has_video {
            let _ = self.decode_current();
        }
        props
    }

    pub(crate) fn tick(&mut self, delta_ms: u64) -> Vec<(String, QmlValue)> {
        let mut props = Vec::new();
        if self.phase != PlaybackPhase::Playing || self.media.is_none() {
            return props;
        }
        let rate = if self.playback_rate.is_finite() && self.playback_rate > 0.0 {
            self.playback_rate
        } else {
            0.0
        };
        let advance = (delta_ms as f64 * rate).round() as u64;
        if advance == 0 {
            return props;
        }
        let previous = self.position_ms;
        let next = self.position_ms.saturating_add(advance);
        if let Some(duration) = self.duration_ms.filter(|d| *d > 0) {
            if next >= duration {
                let crossings = next / duration;
                let remaining = next % duration;
                let (loop_count, playing_pos, ended) = if self.loops < 0 {
                    (
                        self.loop_count
                            .saturating_add(i64::try_from(crossings).unwrap_or(i64::MAX)),
                        Some(remaining),
                        false,
                    )
                } else {
                    let max_loops = self.loops.max(1) as u64;
                    let completed = self.loop_count.max(0) as u64;
                    let remaining_loops = max_loops.saturating_sub(completed);
                    if crossings < remaining_loops {
                        (
                            self.loop_count
                                .saturating_add(i64::try_from(crossings).unwrap_or(i64::MAX)),
                            Some(remaining),
                            false,
                        )
                    } else {
                        (self.loop_count, None, true)
                    }
                };
                if loop_count != self.loop_count {
                    self.loop_count = loop_count;
                    props.push(("loopCount".into(), QmlValue::Number(self.loop_count as f64)));
                }
                if let Some(pos) = playing_pos {
                    self.position_ms = pos;
                    self.last_decoded_position = None;
                    if self.has_video {
                        let _ = self.decode_current();
                    }
                } else {
                    self.position_ms = duration;
                    self.last_decoded_position = None;
                    self.media_status = 6; // EndOfMedia
                    props.push(("mediaStatus".into(), QmlValue::Number(6.0)));
                    self.set_phase(PlaybackPhase::Ended, &mut props);
                    if self.has_video {
                        let _ = self.decode_current();
                    }
                }
                let _ = ended;
            } else {
                self.position_ms = next;
                if self.has_video {
                    let _ = self.decode_current();
                }
            }
        } else {
            self.position_ms = next;
            if self.has_video {
                let _ = self.decode_current();
            }
        }
        if self.position_ms != previous {
            props.push(("position".into(), QmlValue::Number(self.position_ms as f64)));
        }
        props
    }
}

pub(crate) struct AnimatedState {
    pub(crate) source: String,
    media: Option<LoadedMedia>,
    pub(crate) frame_count: i64,
    pub(crate) frame_delays: Vec<u64>,
    pub(crate) start_times: Vec<u64>,
    pub(crate) duration_ms: u64,
    pub(crate) position_ms: f64,
    pub(crate) playing: bool,
    pub(crate) paused: bool,
    pub(crate) loops: i64,
    pub(crate) speed: f64,
    pub(crate) current_frame: i64,
    pub(crate) loop_count: i64,
    pub(crate) frame_slot: u64,
    pub(crate) frame_seq: u64,
    pub(crate) status: i64,
    pub(crate) error: i64,
    pub(crate) error_string: String,
    last_decoded_frame: Option<i64>,
}

impl AnimatedState {
    pub(crate) fn new() -> Self {
        Self {
            source: String::new(),
            media: None,
            frame_count: 0,
            frame_delays: Vec::new(),
            start_times: Vec::new(),
            duration_ms: 0,
            position_ms: 0.0,
            playing: true,
            paused: false,
            loops: 1,
            speed: 1.0,
            current_frame: 0,
            loop_count: 0,
            frame_slot: 0,
            frame_seq: 0,
            status: 0,
            error: 0,
            error_string: String::new(),
            last_decoded_frame: None,
        }
    }

    pub(crate) fn load(
        &mut self,
        source: &str,
        base_dir: Option<&Path>,
    ) -> Vec<(String, QmlValue)> {
        self.source = source.to_string();
        self.media = None;
        self.frame_count = 0;
        self.frame_delays.clear();
        self.start_times.clear();
        self.duration_ms = 0;
        self.position_ms = 0.0;
        self.current_frame = 0;
        self.loop_count = 0;
        self.error = 0;
        self.error_string.clear();
        self.last_decoded_frame = None;
        clear_live_frame_slot(self.frame_slot);
        let mut props = vec![
            ("frameCount".into(), QmlValue::Number(0.0)),
            ("currentFrame".into(), QmlValue::Number(0.0)),
            ("status".into(), QmlValue::Number(2.0)),
        ];
        if source.trim().is_empty() {
            self.status = 0;
            props.push(("status".into(), QmlValue::Number(0.0)));
            return props;
        }
        match load_media_source(source, base_dir) {
            Ok((media, info)) => {
                let delays = if info.duration_ms.is_none() && !info.has_video {
                    Vec::new()
                } else {
                    probe_frame_delays(
                        match &media {
                            LoadedMedia::Test(_) => "",
                            LoadedMedia::File(file) => &file.input,
                        },
                        info.duration_ms,
                    )
                };
                let mut delays = if delays.is_empty() {
                    vec![info.duration_ms.unwrap_or(0).max(1)]
                } else {
                    delays
                };
                if info.duration_ms.is_none() && info.width > 0 {
                    delays = vec![0];
                }
                let count = delays.len().max(1) as i64;
                let mut start = 0u64;
                let mut starts = Vec::with_capacity(delays.len());
                for d in &delays {
                    starts.push(start);
                    start = start.saturating_add(*d);
                }
                self.frame_delays = delays;
                self.start_times = starts;
                self.frame_count = count;
                self.duration_ms = if info.duration_ms.is_none() && self.frame_count <= 1 {
                    0
                } else {
                    start.max(info.duration_ms.unwrap_or(0))
                };
                self.current_frame = 0;
                self.media = Some(media);
                self.status = 1; // Ready
                props.push(("frameCount".into(), QmlValue::Number(count as f64)));
                props.push(("currentFrame".into(), QmlValue::Number(0.0)));
                props.push(("status".into(), QmlValue::Number(1.0)));
                let _ = self.decode_current();
            }
            Err(err) => {
                self.status = 3; // Error
                self.error = 1;
                self.error_string = err;
                props.push(("status".into(), QmlValue::Number(3.0)));
            }
        }
        props
    }

    fn frame_index_at(&self, position_ms: u64) -> i64 {
        if self.frame_count <= 1 || self.frame_delays.len() <= 1 {
            return 0;
        }
        let total: u64 = self.frame_delays.iter().sum();
        if total == 0 {
            return 0;
        }
        let pos = position_ms.min(total.saturating_sub(1));
        let mut index = self.frame_delays.len() - 1;
        for (i, start) in self.start_times.iter().enumerate() {
            let end = start.saturating_add(self.frame_delays[i]);
            if pos < end {
                index = i;
                break;
            }
        }
        index as i64
    }

    pub(crate) fn is_loaded(&self) -> bool {
        self.media.is_some()
    }

    fn decode_current(&mut self) -> Option<LiveVideoFrame> {
        if self.last_decoded_frame == Some(self.current_frame) {
            return None;
        }
        let index = self.current_frame.max(0) as u32;
        let start = self
            .start_times
            .get(self.current_frame.max(0) as usize)
            .copied()
            .unwrap_or(0);
        let frame = match self.media.as_mut() {
            Some(media) => match media.decode_index(index, start) {
                Ok(frame) => frame,
                Err(err) => {
                    self.error = 1;
                    self.error_string = err;
                    return None;
                }
            },
            None => return None,
        };
        self.last_decoded_frame = Some(self.current_frame);
        self.frame_seq = self.frame_seq.wrapping_add(1).max(1);
        let mut frame = frame;
        frame.sequence = self.frame_seq;
        if self.frame_slot != 0 {
            store_live_frame(self.frame_slot, Arc::new(frame.clone()));
        }
        Some(frame)
    }

    pub(crate) fn tick(&mut self, delta_ms: u64) -> Vec<(String, QmlValue)> {
        let mut props = Vec::new();
        if !self.playing || self.paused || self.media.is_none() {
            return props;
        }
        if self.frame_count <= 1 || self.duration_ms == 0 {
            return props;
        }
        let speed = if self.speed.is_finite() && self.speed > 0.0 {
            self.speed
        } else {
            0.0
        };
        if speed == 0.0 {
            return props;
        }
        let total = self.duration_ms as f64;
        let mut next = self.position_ms + delta_ms as f64 * speed;
        if next >= total && total > 0.0 {
            let crossings = (next / total).floor() as i64;
            if self.loops < 0 {
                self.loop_count = self.loop_count.saturating_add(crossings.max(1));
                next %= total;
                props.push(("loopCount".into(), QmlValue::Number(self.loop_count as f64)));
            } else {
                let max_loops = self.loops.max(1);
                let remaining_loops = max_loops.saturating_sub(self.loop_count);
                if crossings.max(1) < remaining_loops {
                    self.loop_count = self.loop_count.saturating_add(crossings.max(1));
                    next %= total;
                    props.push(("loopCount".into(), QmlValue::Number(self.loop_count as f64)));
                } else {
                    next = (total - 0.001).max(0.0);
                }
            }
        }
        self.position_ms = next.min(total.max(0.0));
        let new_index = self.frame_index_at(self.position_ms.round() as u64);
        if new_index != self.current_frame {
            self.current_frame = new_index;
            props.push(("currentFrame".into(), QmlValue::Number(new_index as f64)));
            let _ = self.decode_current();
        }
        props
    }

    pub(crate) fn set_frame(&mut self, frame: i64) -> Vec<(String, QmlValue)> {
        let mut props = Vec::new();
        if self.media.is_none() || self.frame_count <= 0 {
            return props;
        }
        let clamped = frame.clamp(0, self.frame_count - 1);
        let start = self.start_times.get(clamped as usize).copied().unwrap_or(0);
        self.current_frame = clamped;
        self.position_ms = start as f64;
        self.last_decoded_frame = None;
        props.push(("currentFrame".into(), QmlValue::Number(clamped as f64)));
        let _ = self.decode_current();
        props
    }
}

#[derive(Debug, Clone)]
pub(crate) enum MediaRef {
    None,
    Object(ObjectId),
    String(String),
}

impl MediaRef {
    pub(crate) fn from_value(value: &QmlValue) -> Self {
        match value {
            QmlValue::Object(id) => MediaRef::Object(*id),
            QmlValue::String(s) if !s.is_empty() => MediaRef::String(s.clone()),
            QmlValue::Number(n) if *n != 0.0 => MediaRef::String(n.to_string()),
            _ => MediaRef::None,
        }
    }
}

pub(crate) struct OutputState {
    pub(crate) frame_slot: u64,
    pub(crate) source: MediaRef,
    pub(crate) last_source_seq: u64,
}

impl OutputState {
    pub(crate) fn new(frame_slot: u64) -> Self {
        Self {
            frame_slot,
            source: MediaRef::None,
            last_source_seq: 0,
        }
    }
}

pub(crate) struct RelayState {
    pub(crate) frame_slot: u64,
    pub(crate) source: MediaRef,
    pub(crate) sink: Option<ObjectId>,
    pub(crate) paused: bool,
    pub(crate) max_fps: f64,
    pub(crate) ready: bool,
    pub(crate) last_source_seq: u64,
    pub(crate) last_copy_clock: f64,
}

impl RelayState {
    pub(crate) fn new(frame_slot: u64) -> Self {
        Self {
            frame_slot,
            source: MediaRef::None,
            sink: None,
            paused: false,
            max_fps: 30.0,
            ready: false,
            last_source_seq: 0,
            last_copy_clock: 0.0,
        }
    }
}

#[derive(Clone)]
pub(crate) enum MediaEntry {
    Player(Rc<RefCell<PlayerState>>),
    Animated(Rc<RefCell<AnimatedState>>),
    Output(Rc<RefCell<OutputState>>),
    Relay(Rc<RefCell<RelayState>>),
}

impl MediaEntry {
    pub(crate) fn frame_slot(&self) -> u64 {
        match self {
            MediaEntry::Player(rc) => rc.borrow().frame_slot,
            MediaEntry::Animated(rc) => rc.borrow().frame_slot,
            MediaEntry::Output(rc) => rc.borrow().frame_slot,
            MediaEntry::Relay(rc) => rc.borrow().frame_slot,
        }
    }

    pub(crate) fn source_string(&self) -> Option<String> {
        match self {
            MediaEntry::Player(rc) => Some(rc.borrow().source.clone()),
            MediaEntry::Animated(rc) => Some(rc.borrow().source.clone()),
            MediaEntry::Output(rc) => match &rc.borrow().source {
                MediaRef::String(s) => Some(s.clone()),
                _ => None,
            },
            MediaEntry::Relay(rc) => match &rc.borrow().source {
                MediaRef::String(s) => Some(s.clone()),
                _ => None,
            },
        }
    }
}

pub(crate) fn find_frame_slot_by_source(
    media: &HashMap<ObjectId, MediaEntry>,
    source: &str,
) -> Option<u64> {
    media.values().find_map(|entry| {
        if matches!(entry, MediaEntry::Player(_) | MediaEntry::Animated(_))
            && entry.source_string().as_deref() == Some(source)
        {
            Some(entry.frame_slot())
        } else {
            None
        }
    })
}
