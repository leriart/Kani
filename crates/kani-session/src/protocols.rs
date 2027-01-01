//! Session/security protocol contract conversions.
//!
//! Re-exports the pure protocol state models from `kani-wayland` and converts
//! them into the existing [`SessionPlan`]/[`WindowConfig`] models consumed by
//! `kani-session` and `kani-host`.

pub use kani_wayland::protocols::*;
use kani_wayland::{InputRegion, WindowSpec};

use crate::model::{ExclusionMode, SessionPlan, WindowConfig, WindowRole};

/// Convert a lock surface state into a session window config (overlay lock
/// window with full-output anchors and exclusive keyboard focus).
pub fn lock_surface_to_config(surface: &LockSurfaceState) -> WindowConfig {
    let spec: WindowSpec = surface.spec.to_window_spec();
    let mut config = WindowConfig::from_wayland_spec(WindowRole::SessionLock, &spec);
    config.screen = surface.spec.output.clone();
    config.size = Some(surface.logical_size);
    config.exclusive_zone = Some(0);
    config.exclusion_mode = ExclusionMode::Normal;
    config.keyboard_interactivity = surface.spec.keyboard_interactivity;
    config.focusable = true;
    config.namespace = "session-lock".to_string();
    config.instance = match &surface.spec.output {
        Some(output) => format!("session-lock-{output}"),
        None => "session-lock".to_string(),
    };
    config
}

/// Convert a screen-corner overlay spec into a session window config.
pub fn screen_corner_to_config(
    spec: &kani_wayland::ScreenCornerSpec,
) -> WindowConfig {
    let wayland_spec = spec.to_window_spec();
    let mut config = WindowConfig::from_wayland_spec(WindowRole::ScreenCorner, &wayland_spec);
    config.screen = spec.output.clone();
    config.layer = spec.layer;
    config.anchors = spec.corner.anchors();
    config.size = Some(spec.size);
    config.margins = spec.margins;
    config.exclusive_zone = Some(0);
    config.keyboard_interactivity = kani_wayland::KeyboardInteractivity::None;
    config.focusable = false;
    config.namespace = spec.corner.namespace().to_string();
    config.instance = spec.corner.namespace().to_string();
    config.mask = Some(spec.input_region());
    config.click_through = Some(spec.click_through);
    config
}

/// Host-facing aggregate of session/security protocol state.
///
/// The fields mirror `kani_wayland::SessionProtocols` while also exposing
/// conversions into `SessionPlan` / `WindowConfig` models.
#[derive(Debug, Clone, Default)]
pub struct SessionProtocolContract {
    pub protocols: kani_wayland::SessionProtocols,
}

impl SessionProtocolContract {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn from_protocols(protocols: kani_wayland::SessionProtocols) -> Self {
        Self { protocols }
    }

    pub fn protocols(&self) -> &kani_wayland::SessionProtocols {
        &self.protocols
    }

    pub fn protocols_mut(&mut self) -> &mut kani_wayland::SessionProtocols {
        &mut self.protocols
    }

    pub fn lock(&self) -> &SessionLockState {
        &self.protocols.lock
    }

    pub fn lock_mut(&mut self) -> &mut SessionLockState {
        &mut self.protocols.lock
    }

    pub fn capture(&self) -> &CaptureState {
        &self.protocols.capture
    }

    pub fn capture_mut(&mut self) -> &mut CaptureState {
        &mut self.protocols.capture
    }

    pub fn idle_inhibit(&self) -> &IdleInhibitState {
        &self.protocols.idle_inhibit
    }

    pub fn idle_monitor(&self) -> &IdleMonitorState {
        &self.protocols.idle_monitor
    }

    pub fn shortcut_inhibit(&self) -> &ShortcutInhibitState {
        &self.protocols.shortcut_inhibit
    }

    pub fn background_effect(&self) -> &BackgroundEffectState {
        &self.protocols.background_effect
    }

    pub fn screen_corners(&self) -> &ScreenCornerState {
        &self.protocols.screen_corners
    }

    pub fn global_shortcuts(&self) -> &GlobalShortcutsState {
        &self.protocols.global_shortcuts
    }

    pub fn windows(&self) -> &std::collections::BTreeMap<kani_wayland::SurfaceId, WindowControlState> {
        &self.protocols.windows
    }

    /// Lock surfaces as session window configs.
    pub fn lock_window_configs(&self) -> Vec<WindowConfig> {
        self.protocols
            .lock
            .surfaces()
            .map(lock_surface_to_config)
            .collect()
    }

    /// Screen corner overlays as session window configs.
    pub fn corner_window_configs(&self) -> Vec<WindowConfig> {
        self.protocols
            .screen_corners
            .specs()
            .map(screen_corner_to_config)
            .collect()
    }

    /// Convert lock + screen-corner overlay state into an existing
    /// `SessionPlan` that `Session::apply_plan` and `HeadlessShell` accept.
    pub fn to_session_plan(&self) -> SessionPlan {
        let mut windows = self.lock_window_configs();
        windows.extend(self.corner_window_configs());
        SessionPlan::from_windows(windows)
    }

    /// Alias used by `kani-host`: host plans are ordinary `SessionPlan`s.
    pub fn to_host_plan(&self) -> SessionPlan {
        self.to_session_plan()
    }

    /// Active capture requests and their target outputs, useful to decide
    /// which host window/output needs a screencopy frame.
    pub fn capture_outputs(&self) -> Vec<String> {
        let mut outputs: Vec<String> = self
            .protocols
            .capture
            .requests()
            .filter_map(|request| request.target.output_name().map(str::to_string))
            .collect();
        outputs.sort();
        outputs.dedup();
        outputs
    }

    /// Pending capture request descriptors.
    pub fn capture_requests(&self) -> Vec<&CaptureRequest> {
        self.protocols.capture.requests().collect()
    }

    /// All pending session/security protocol actions.
    pub fn actions(&self) -> Vec<SessionProtocolAction> {
        self.protocols.actions()
    }

    /// Drain all pending session/security protocol actions.
    pub fn take_actions(&mut self) -> Vec<SessionProtocolAction> {
        self.protocols.take_actions()
    }
}

/// Convert background-effect blur regions into input-region-like masks for
/// host renderer hints.
pub fn blur_region_for_surface(
    state: &BackgroundEffectState,
    surface: kani_wayland::SurfaceId,
) -> Option<InputRegion> {
    state
        .effect_for_surface(surface)
        .and_then(|effect| effect.blur_region.clone())
}
