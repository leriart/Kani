//! Pure state model for `ext-session-lock-v1`.
//!
//! The protocol lets a privileged client lock the session by creating an
//! `ext_session_lock_v1` object and one `ext_session_lock_surface_v1` per
//! output.  The compositor sends `locked` once every lock surface is
//! configured; `finished` ends the lock.  This module mirrors that lifecycle
//! without a live Wayland connection.

use std::collections::BTreeMap;

use crate::spec::{Anchors, KeyboardInteractivity, Layer, WindowSpec};

/// Identifier of a session lock surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct LockSurfaceId(pub u64);

/// Lifecycle of the session lock.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SessionLockPhase {
    Unlocked,
    /// `lock` was sent; waiting for all lock surfaces to be configured and for
    /// the compositor's `locked` event.
    Locking,
    /// Compositor confirmed the lock.  Surfaces are visible and modal.
    Locked,
    /// Lock was unlocked or the compositor sent `finished`.
    Finished,
}

impl SessionLockPhase {
    pub const fn is_locked(self) -> bool {
        matches!(self, SessionLockPhase::Locked)
    }

    pub const fn is_active(self) -> bool {
        matches!(self, SessionLockPhase::Locking | SessionLockPhase::Locked)
    }
}

/// Description of one lock surface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockSurfaceSpec {
    /// Target output connector name; `None` lets the compositor pick.
    pub output: Option<String>,
    /// Requested logical size; zero lets the compositor decide.
    pub width: u32,
    pub height: u32,
    /// Keyboard focus policy requested for the lock surface.
    pub keyboard_interactivity: KeyboardInteractivity,
}

impl LockSurfaceSpec {
    pub fn new(output: Option<String>, width: u32, height: u32) -> Self {
        Self {
            output,
            width,
            height,
            keyboard_interactivity: KeyboardInteractivity::Exclusive,
        }
    }

    /// Convert to the layer-shell window spec used for rendering/planning the
    /// lock overlay in the shell host.  A lock surface always covers the
    /// output on the overlay layer and accepts keyboard input.
    pub fn to_window_spec(&self) -> WindowSpec {
        WindowSpec {
            layer: Layer::Overlay,
            namespace: "session-lock".to_string(),
            anchors: Anchors::ALL,
            size: Some((self.width, self.height)),
            margins: Default::default(),
            exclusive_zone: Some(0),
            keyboard_interactivity: self.keyboard_interactivity,
            output: self.output.clone(),
            scale: 1.0,
            xdg: false,
        }
    }
}

/// Pixel content staged for a lock surface: the QML `color` plus filled
/// rectangles of the `WlSessionLockSurface.contentItem` scene (in logical
/// pixels). The live client rasterizes this into the lock surface shm buffer
/// instead of presenting a blank host buffer.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LockSurfaceContent {
    /// Background `color` (`None` = opaque black, matching the QML default).
    pub color: Option<[u8; 4]>,
    /// Filled rectangles `(x, y, width, height, rgba)` in painter order.
    pub rects: Vec<(i32, i32, u32, u32, [u8; 4])>,
}

impl LockSurfaceContent {
    pub fn new(color: Option<[u8; 4]>) -> Self {
        Self {
            color,
            rects: Vec::new(),
        }
    }

    pub fn push_rect(&mut self, x: i32, y: i32, width: u32, height: u32, color: [u8; 4]) {
        if width > 0 && height > 0 {
            self.rects.push((x, y, width, height, color));
        }
    }

    pub fn is_blank(&self) -> bool {
        self.rects.is_empty()
    }
}

/// State of one lock surface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockSurfaceState {
    pub id: LockSurfaceId,
    pub spec: LockSurfaceSpec,
    pub configured: bool,
    pub committed: bool,
    pub mapped: bool,
    pub last_serial: Option<u32>,
    pub logical_size: (u32, u32),
    /// Staged QML-rendered content (see [`LockSurfaceContent`]).
    pub content: LockSurfaceContent,
}

/// Actions emitted by [`SessionLockState`] for the protocol glue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LockAction {
    Lock {
        serial: u32,
    },
    CreateSurface {
        surface: LockSurfaceId,
        spec: LockSurfaceSpec,
    },
    AckConfigure {
        surface: LockSurfaceId,
        serial: u32,
    },
    CommitSurface {
        surface: LockSurfaceId,
    },
    DestroySurface {
        surface: LockSurfaceId,
    },
    UnlockAndDestroy,
}

/// Error from session lock state operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LockError {
    AlreadyLocked,
    NotLocking,
    UnknownSurface(LockSurfaceId),
    DuplicateOutput(String),
    SerialMismatch { expected: u32, got: u32 },
}

impl std::fmt::Display for LockError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            LockError::AlreadyLocked => write!(f, "session is already locked or locking"),
            LockError::NotLocking => write!(f, "session lock is not active"),
            LockError::UnknownSurface(id) => write!(f, "unknown lock surface {}", id.0),
            LockError::DuplicateOutput(output) => {
                write!(f, "a lock surface already exists for output {output}")
            }
            LockError::SerialMismatch { expected, got } => {
                write!(f, "lock serial mismatch: expected {expected}, got {got}")
            }
        }
    }
}

impl std::error::Error for LockError {}

/// Pure `ext-session-lock` state machine.
#[derive(Debug, Clone, Default)]
pub struct SessionLockState {
    phase: SessionLockPhase,
    lock_serial: Option<u32>,
    surfaces: BTreeMap<LockSurfaceId, LockSurfaceState>,
    next_surface_id: u64,
    actions: Vec<LockAction>,
}

impl Default for SessionLockPhase {
    fn default() -> Self {
        SessionLockPhase::Unlocked
    }
}

impl SessionLockState {
    pub fn new() -> Self {
        Self {
            phase: SessionLockPhase::Unlocked,
            lock_serial: None,
            surfaces: BTreeMap::new(),
            next_surface_id: 1,
            actions: Vec::new(),
        }
    }

    pub fn phase(&self) -> SessionLockPhase {
        self.phase
    }

    pub fn lock_serial(&self) -> Option<u32> {
        self.lock_serial
    }

    pub fn surfaces(&self) -> impl Iterator<Item = &LockSurfaceState> {
        self.surfaces.values()
    }

    pub fn surface(&self, id: LockSurfaceId) -> Option<&LockSurfaceState> {
        self.surfaces.get(&id)
    }

    pub fn actions(&self) -> &[LockAction] {
        &self.actions
    }

    pub fn take_actions(&mut self) -> Vec<LockAction> {
        std::mem::take(&mut self.actions)
    }

    /// All lock surfaces are configured and committed.
    pub fn all_surfaces_ready(&self) -> bool {
        !self.surfaces.is_empty()
            && self
                .surfaces
                .values()
                .all(|surface| surface.configured && surface.committed)
    }

    /// Client requests a session lock (`ext_session_lock_manager_v1.lock`).
    pub fn lock(&mut self, serial: u32) -> Result<(), LockError> {
        if self.phase != SessionLockPhase::Unlocked && self.phase != SessionLockPhase::Finished {
            return Err(LockError::AlreadyLocked);
        }
        self.phase = SessionLockPhase::Locking;
        self.lock_serial = Some(serial);
        self.surfaces.clear();
        self.actions.push(LockAction::Lock { serial });
        Ok(())
    }

    /// Create a lock surface for an output while locking/locked.
    pub fn create_surface(&mut self, spec: LockSurfaceSpec) -> Result<LockSurfaceId, LockError> {
        if !self.phase.is_active() {
            return Err(LockError::NotLocking);
        }
        if let Some(output) = spec.output.as_deref() {
            if self
                .surfaces
                .values()
                .any(|surface| surface.spec.output.as_deref() == Some(output))
            {
                return Err(LockError::DuplicateOutput(output.to_string()));
            }
        }
        let id = LockSurfaceId(self.next_surface_id);
        self.next_surface_id += 1;
        self.surfaces.insert(
            id,
            LockSurfaceState {
                id,
                spec: spec.clone(),
                configured: false,
                committed: false,
                mapped: false,
                last_serial: None,
                logical_size: (0, 0),
                content: LockSurfaceContent::default(),
            },
        );
        self.actions
            .push(LockAction::CreateSurface { surface: id, spec });
        Ok(id)
    }

    /// Handle `ext_session_lock_surface_v1.configure`.
    pub fn configure(
        &mut self,
        id: LockSurfaceId,
        serial: u32,
        width: u32,
        height: u32,
    ) -> Result<(), LockError> {
        let surface = self
            .surfaces
            .get_mut(&id)
            .ok_or(LockError::UnknownSurface(id))?;
        surface.configured = true;
        surface.last_serial = Some(serial);
        surface.logical_size = (
            if width > 0 { width } else { surface.spec.width },
            if height > 0 {
                height
            } else {
                surface.spec.height
            },
        );
        self.actions.push(LockAction::AckConfigure {
            surface: id,
            serial,
        });
        Ok(())
    }

    /// Stage QML-rendered content for the next commit of this surface.
    /// The live client rasterizes it into the shm buffer on commit.
    pub fn set_content(
        &mut self,
        id: LockSurfaceId,
        content: LockSurfaceContent,
    ) -> Result<(), LockError> {
        let surface = self
            .surfaces
            .get_mut(&id)
            .ok_or(LockError::UnknownSurface(id))?;
        surface.content = content;
        Ok(())
    }

    /// Commit the lock surface content (as the client would after acking).
    pub fn commit(&mut self, id: LockSurfaceId) -> Result<(), LockError> {
        let surface = self
            .surfaces
            .get_mut(&id)
            .ok_or(LockError::UnknownSurface(id))?;
        if !surface.configured {
            return Err(LockError::NotLocking);
        }
        surface.committed = true;
        self.actions.push(LockAction::CommitSurface { surface: id });
        Ok(())
    }

    /// Compositor confirms `ext_session_lock_v1.locked` with the lock serial.
    pub fn locked(&mut self, serial: u32) -> Result<(), LockError> {
        if self.phase != SessionLockPhase::Locking {
            return Err(LockError::NotLocking);
        }
        if let Some(expected) = self.lock_serial {
            if expected != serial {
                return Err(LockError::SerialMismatch {
                    expected,
                    got: serial,
                });
            }
        }
        if !self.all_surfaces_ready() {
            return Err(LockError::NotLocking);
        }
        self.phase = SessionLockPhase::Locked;
        for surface in self.surfaces.values_mut() {
            surface.mapped = true;
        }
        Ok(())
    }

    /// Client unlocks and destroys the lock (`unlock_and_destroy`).
    pub fn unlock_and_destroy(&mut self) -> Result<(), LockError> {
        if !self.phase.is_active() {
            return Err(LockError::NotLocking);
        }
        self.finish_internal();
        self.actions.push(LockAction::UnlockAndDestroy);
        Ok(())
    }

    /// Compositor ends the lock spontaneously (`finished`), for example when
    /// the session is unlocked externally.
    pub fn finished(&mut self) {
        if self.phase.is_active() {
            self.finish_internal();
        }
    }

    fn finish_internal(&mut self) {
        let ids: Vec<LockSurfaceId> = self.surfaces.keys().copied().collect();
        for id in ids {
            self.actions
                .push(LockAction::DestroySurface { surface: id });
        }
        self.surfaces.clear();
        self.phase = SessionLockPhase::Finished;
    }
}
