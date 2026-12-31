// SPDX-License-Identifier: AGPL-3.0-only
//! Environment/socket detection and provider registry/router.

use std::path::{Path, PathBuf};

use crate::error::{Result, WmError};
use crate::model::DegradationCode;
use crate::provider::{ProviderKind, WmProvider};
use crate::providers::ext_workspace::ExtWorkspaceProvider;
use crate::providers::hyprland::{HyprlandPaths, HyprlandProvider};
use crate::providers::i3::I3Provider;
use crate::providers::niri::NiriProvider;
use crate::service::WindowManagerService;

/// Environment snapshot used for provider detection. Kept as a plain value so
/// detection tests never depend on the process environment or live sockets.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WmEnvironment {
    pub hyprland_instance_signature: Option<String>,
    pub sway_sock: Option<String>,
    pub i3_sock: Option<String>,
    pub niri_socket: Option<String>,
    pub wayland_display: Option<String>,
    pub xdg_runtime_dir: Option<String>,
    /// Explicit override (`KANI_WM_PROVIDER`); `"none"` disables detection.
    pub provider_override: Option<String>,
    /// Set when the Wayland registry advertises `ext_workspace_manager_v1`.
    pub ext_workspace: bool,
}

impl WmEnvironment {
    /// Read detection variables from the current process environment.
    pub fn from_env() -> Self {
        Self::from_pairs(std::env::vars())
    }

    /// Build an environment snapshot from key/value pairs (used by tests).
    pub fn from_pairs<I, K, V>(pairs: I) -> Self
    where
        I: IntoIterator<Item = (K, V)>,
        K: Into<String>,
        V: Into<String>,
    {
        let mut env = Self::default();
        for (key, value) in pairs {
            let key = key.into();
            let value = value.into();
            match key.as_str() {
                "HYPRLAND_INSTANCE_SIGNATURE" => env.hyprland_instance_signature = non_empty(value),
                "SWAYSOCK" => env.sway_sock = non_empty(value),
                "I3SOCK" => env.i3_sock = non_empty(value),
                "NIRI_SOCKET" => env.niri_socket = non_empty(value),
                "WAYLAND_DISPLAY" => env.wayland_display = non_empty(value),
                "XDG_RUNTIME_DIR" => env.xdg_runtime_dir = non_empty(value),
                "KANI_WM_PROVIDER" => env.provider_override = non_empty(value),
                "KANI_WM_EXT_WORKSPACE" => {
                    env.ext_workspace = matches!(
                        value.trim().to_ascii_lowercase().as_str(),
                        "1" | "true" | "yes" | "on"
                    );
                }
                _ => {}
            }
        }
        env
    }

    /// Candidate Hyprland socket path pairs (XDG runtime dir first, then the
    /// classic `/tmp/hypr` location).
    pub fn hyprland_paths(&self) -> Vec<HyprlandPaths> {
        HyprlandPaths::candidates(self)
    }

    /// Detect a provider using the real filesystem (`Path::exists`) as probe.
    pub fn detect(&self) -> Option<ProviderKind> {
        self.detect_with_probe(&|path| path.exists())
    }

    /// Pure detection using an injectable path probe. No sockets are opened.
    pub fn detect_with_probe(&self, exists: &dyn Fn(&Path) -> bool) -> Option<ProviderKind> {
        if let Some(override_value) = &self.provider_override {
            let trimmed = override_value.trim().to_ascii_lowercase();
            if matches!(trimmed.as_str(), "none" | "off" | "disabled" | "0") {
                return None;
            }
            if let Some(kind) = ProviderKind::parse(&trimmed) {
                return Some(kind);
            }
        }

        // Hyprland: env signature plus both IPC sockets.
        for paths in self.hyprland_paths() {
            if exists(&paths.request_socket) && exists(&paths.event_socket) {
                return Some(ProviderKind::Hyprland);
            }
        }

        // niri: explicit NIRI_SOCKET path.
        if let Some(socket) = &self.niri_socket {
            if exists(Path::new(socket)) {
                return Some(ProviderKind::Niri);
            }
        }

        // Sway/i3: SWAYSOCK takes precedence over I3SOCK.
        if let Some(socket) = &self.sway_sock {
            if exists(Path::new(socket)) {
                return Some(ProviderKind::I3);
            }
        }
        if let Some(socket) = &self.i3_sock {
            if exists(Path::new(socket)) {
                return Some(ProviderKind::I3);
            }
        }

        // ext-workspace is a Wayland global, not a socket; the embedder sets
        // the flag after registry roundtrip (or KANI_WM_EXT_WORKSPACE=1).
        if self.ext_workspace {
            return Some(ProviderKind::ExtWorkspace);
        }

        None
    }

    /// Selected WMI path for i3/sway, if any.
    pub fn i3_socket_path(&self) -> Option<PathBuf> {
        self.sway_sock
            .as_ref()
            .or(self.i3_sock.as_ref())
            .map(PathBuf::from)
    }

    /// Selected niri socket path, if any.
    pub fn niri_socket_path(&self) -> Option<PathBuf> {
        self.niri_socket.as_ref().map(PathBuf::from)
    }
}

fn non_empty(value: String) -> Option<String> {
    if value.trim().is_empty() {
        None
    } else {
        Some(value)
    }
}

/// Factory creating a provider for a detected environment.
pub type ProviderFactory = Box<dyn Fn(&WmEnvironment) -> Result<Box<dyn WmProvider>>>;

/// Registry/router mapping detected provider kinds to injected factories.
#[derive(Default)]
pub struct ProviderRegistry {
    entries: Vec<(ProviderKind, ProviderFactory)>,
}

impl ProviderRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registry with the live IPC providers (Hyprland, i3/Sway, niri).
    ///
    /// Factories only open sockets when [`ProviderRegistry::route`] actually
    /// selects that provider; registering the registry never connects.
    pub fn with_defaults() -> Self {
        let mut registry = Self::new();
        registry.register(ProviderKind::Hyprland, |env| {
            Ok(Box::new(HyprlandProvider::connect(env)?))
        });
        registry.register(ProviderKind::I3, |env| {
            Ok(Box::new(I3Provider::connect(env)?))
        });
        registry.register(ProviderKind::Niri, |env| {
            Ok(Box::new(NiriProvider::connect(env)?))
        });
        registry.register(ProviderKind::ExtWorkspace, |_env| {
            Ok(Box::new(ExtWorkspaceProvider::new(Vec::new())))
        });
        registry
    }

    /// Register (or replace) the factory for a provider kind.
    pub fn register<F>(&mut self, kind: ProviderKind, factory: F)
    where
        F: Fn(&WmEnvironment) -> Result<Box<dyn WmProvider>> + 'static,
    {
        self.entries.retain(|(existing, _)| *existing != kind);
        self.entries.push((kind, Box::new(factory)));
    }

    pub fn contains(&self, kind: ProviderKind) -> bool {
        self.entries.iter().any(|(existing, _)| *existing == kind)
    }

    pub fn kinds(&self) -> Vec<ProviderKind> {
        self.entries.iter().map(|(kind, _)| *kind).collect()
    }

    /// Route to the detected provider using the real filesystem as probe.
    pub fn route(&self, env: &WmEnvironment) -> Option<Result<Box<dyn WmProvider>>> {
        self.route_with_probe(env, &|path| path.exists())
    }

    /// Pure routing with an injectable path probe.
    pub fn route_with_probe(
        &self,
        env: &WmEnvironment,
        exists: &dyn Fn(&Path) -> bool,
    ) -> Option<Result<Box<dyn WmProvider>>> {
        let kind = env.detect_with_probe(exists)?;
        let Some((_, factory)) = self.entries.iter().find(|(k, _)| *k == kind) else {
            return Some(Err(WmError::Unavailable(format!(
                "detected provider '{}' is not registered",
                kind.name()
            ))));
        };
        Some(factory(env))
    }

    /// Build a service from the detected provider.
    pub fn service(&self, env: &WmEnvironment) -> WindowManagerService {
        self.service_with_probe(env, &|path| path.exists())
    }

    /// Build a service from the detected provider using an injectable probe.
    pub fn service_with_probe(
        &self,
        env: &WmEnvironment,
        exists: &dyn Fn(&Path) -> bool,
    ) -> WindowManagerService {
        match self.route_with_probe(env, exists) {
            Some(Ok(provider)) => WindowManagerService::with_provider(provider),
            Some(Err(err)) => WindowManagerService::unavailable_with(
                DegradationCode::ProviderUnavailable,
                err.to_string(),
            ),
            None => WindowManagerService::new(),
        }
    }
}
