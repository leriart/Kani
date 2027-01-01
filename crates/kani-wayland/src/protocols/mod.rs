//! Pure session/security protocol models.
//!
//! These modules expose protocol contract types and deterministic state
//! machines for protocols that Kani plans to bind on a live compositor:
//! `ext-session-lock-v1`, `wlr-screencopy-v1`/`ext-image-copy-capture-v1`,
//! `zwp_idle_inhibit_manager_v1`, `ext_idle_notifier_v1`,
//! `zwp_keyboard_shortcuts_inhibit_manager_v1`, `ext_background_effect_v1`,
//! screen-corner overlays, global shortcuts and xdg-toplevel resize/configure.
//! No live Wayland connection is required to construct or test them.

pub mod capture;
pub mod controls;
pub mod inhibit;
pub mod session_lock;

pub use capture::{
    CaptureAction, CaptureBufferInfo, CaptureDamage, CaptureError, CaptureEvent, CaptureFrameInfo,
    CaptureId, CapturePhase, CaptureProtocol, CaptureRequest, CaptureState, CaptureTarget,
};
pub use controls::{
    BackgroundEffect, BackgroundEffectAction, BackgroundEffectCapabilities, BackgroundEffectId,
    BackgroundEffectState, GlobalShortcut, GlobalShortcutAction, GlobalShortcutError,
    GlobalShortcutId, GlobalShortcutPhase, GlobalShortcutSignal, GlobalShortcutsState, ResizeEdge,
    ScreenCorner, ScreenCornerSpec, ScreenCornerState, ToplevelConfigure, ToplevelState,
    WindowControlAction, WindowControlError, WindowControlState,
};
pub use inhibit::{
    IdleInhibitAction, IdleInhibitState, IdleInhibitor, IdleInhibitorId, IdleMonitorAction,
    IdleMonitorState, IdleNotification, IdleNotificationId, IdlePhase, ShortcutInhibitAction,
    ShortcutInhibitError, ShortcutInhibitState, ShortcutInhibitor, ShortcutInhibitorId,
};
pub use session_lock::{
    LockAction, LockError, LockSurfaceContent, LockSurfaceId, LockSurfaceSpec, LockSurfaceState,
    SessionLockPhase, SessionLockState,
};

/// Combined action emitted by any of the session/security protocol models.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionProtocolAction {
    Lock(LockAction),
    Capture(CaptureAction),
    IdleInhibit(IdleInhibitAction),
    IdleMonitor(IdleMonitorAction),
    ShortcutInhibit(ShortcutInhibitAction),
    BackgroundEffect(BackgroundEffectAction),
    GlobalShortcut(GlobalShortcutAction),
}

use crate::input::InputRegion;

/// Aggregate contract state for the session/security protocols, convenient for
/// host/session integration and tests.
#[derive(Debug, Clone, Default)]
pub struct SessionProtocols {
    pub lock: SessionLockState,
    pub capture: CaptureState,
    pub idle_inhibit: IdleInhibitState,
    pub idle_monitor: IdleMonitorState,
    pub shortcut_inhibit: ShortcutInhibitState,
    pub background_effect: BackgroundEffectState,
    pub screen_corners: ScreenCornerState,
    pub global_shortcuts: GlobalShortcutsState,
    pub windows: std::collections::BTreeMap<crate::state::SurfaceId, WindowControlState>,
}

impl SessionProtocols {
    pub fn new() -> Self {
        Self::default()
    }

    /// Track a tiled/floating window's configure state.
    pub fn window_mut(&mut self, surface: crate::state::SurfaceId) -> &mut WindowControlState {
        self.windows
            .entry(surface)
            .or_insert_with(|| WindowControlState::new(surface))
    }

    /// Register the standard four click-through corner overlays for an output.
    pub fn install_screen_corners(&mut self, output: Option<&str>, size: (u32, u32), radius: u32) {
        self.screen_corners = ScreenCornerState::standard(output, size, radius, true);
    }

    /// Set a blur region on an existing background effect.
    pub fn set_blur_region(
        &mut self,
        id: BackgroundEffectId,
        region: Option<InputRegion>,
    ) -> Result<(), &'static str> {
        self.background_effect.set_blur_region(id, region)
    }

    /// True when any active idle inhibitor or active shortcut inhibitor exists.
    pub fn is_security_active(&self) -> bool {
        self.lock.phase().is_active() || self.idle_inhibit.is_inhibited()
    }

    /// Actions emitted by all session/security protocol models.
    pub fn actions(&self) -> Vec<SessionProtocolAction> {
        let mut out = Vec::new();
        out.extend(
            self.lock
                .actions()
                .iter()
                .cloned()
                .map(SessionProtocolAction::Lock),
        );
        out.extend(
            self.capture
                .actions()
                .iter()
                .cloned()
                .map(SessionProtocolAction::Capture),
        );
        out.extend(
            self.idle_inhibit
                .actions()
                .iter()
                .cloned()
                .map(SessionProtocolAction::IdleInhibit),
        );
        out.extend(
            self.idle_monitor
                .actions()
                .iter()
                .cloned()
                .map(SessionProtocolAction::IdleMonitor),
        );
        out.extend(
            self.shortcut_inhibit
                .actions()
                .iter()
                .cloned()
                .map(SessionProtocolAction::ShortcutInhibit),
        );
        out.extend(
            self.background_effect
                .actions()
                .iter()
                .cloned()
                .map(SessionProtocolAction::BackgroundEffect),
        );
        out.extend(
            self.global_shortcuts
                .actions()
                .iter()
                .cloned()
                .map(SessionProtocolAction::GlobalShortcut),
        );
        out
    }

    /// Drain every pending session/security protocol action.
    pub fn take_actions(&mut self) -> Vec<SessionProtocolAction> {
        let mut out = Vec::new();
        out.extend(
            self.lock
                .take_actions()
                .into_iter()
                .map(SessionProtocolAction::Lock),
        );
        out.extend(
            self.capture
                .take_actions()
                .into_iter()
                .map(SessionProtocolAction::Capture),
        );
        out.extend(
            self.idle_inhibit
                .take_actions()
                .into_iter()
                .map(SessionProtocolAction::IdleInhibit),
        );
        out.extend(
            self.idle_monitor
                .take_actions()
                .into_iter()
                .map(SessionProtocolAction::IdleMonitor),
        );
        out.extend(
            self.shortcut_inhibit
                .take_actions()
                .into_iter()
                .map(SessionProtocolAction::ShortcutInhibit),
        );
        out.extend(
            self.background_effect
                .take_actions()
                .into_iter()
                .map(SessionProtocolAction::BackgroundEffect),
        );
        out.extend(
            self.global_shortcuts
                .take_actions()
                .into_iter()
                .map(SessionProtocolAction::GlobalShortcut),
        );
        out
    }
}
