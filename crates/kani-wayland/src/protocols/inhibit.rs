//! Pure models for idle-inhibit, idle-notify and keyboard-shortcuts-inhibit.

use std::collections::BTreeMap;

use crate::state::SurfaceId;

// ---------------------------------------------------------------------------
// zwp_idle_inhibit_manager_v1
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct IdleInhibitorId(pub u64);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdleInhibitor {
    pub id: IdleInhibitorId,
    /// Surface keeping the session awake; `None` for headless/global inhibitors.
    pub surface: Option<SurfaceId>,
    pub reason: Option<String>,
    pub active: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdleInhibitAction {
    CreateInhibitor {
        id: IdleInhibitorId,
        surface: Option<SurfaceId>,
    },
    DestroyInhibitor { id: IdleInhibitorId },
}

#[derive(Debug, Clone, Default)]
pub struct IdleInhibitState {
    next_id: u64,
    inhibitors: BTreeMap<IdleInhibitorId, IdleInhibitor>,
    actions: Vec<IdleInhibitAction>,
}

impl IdleInhibitState {
    pub fn new() -> Self {
        Self {
            next_id: 1,
            inhibitors: BTreeMap::new(),
            actions: Vec::new(),
        }
    }

    /// Create an inhibitor for `surface` (`zwp_idle_inhibit_manager_v1.create_inhibitor`).
    pub fn create(&mut self, surface: Option<SurfaceId>, reason: Option<String>) -> IdleInhibitorId {
        let id = IdleInhibitorId(self.next_id);
        self.next_id += 1;
        self.inhibitors.insert(
            id,
            IdleInhibitor {
                id,
                surface,
                reason,
                active: true,
            },
        );
        self.actions
            .push(IdleInhibitAction::CreateInhibitor { id, surface });
        id
    }

    /// Explicitly deactivate an inhibitor without destroying the object.
    pub fn set_active(&mut self, id: IdleInhibitorId, active: bool) -> bool {
        if let Some(inhibitor) = self.inhibitors.get_mut(&id) {
            inhibitor.active = active;
            true
        } else {
            false
        }
    }

    /// Destroy an inhibitor (`zwp_idle_inhibitor_v1.destroy`).
    pub fn destroy(&mut self, id: IdleInhibitorId) -> bool {
        if self.inhibitors.remove(&id).is_some() {
            self.actions
                .push(IdleInhibitAction::DestroyInhibitor { id });
            true
        } else {
            false
        }
    }

    /// Destroy all inhibitors associated with a surface (surface destroyed).
    pub fn surface_destroyed(&mut self, surface: SurfaceId) {
        let ids: Vec<IdleInhibitorId> = self
            .inhibitors
            .values()
            .filter(|inhibitor| inhibitor.surface == Some(surface))
            .map(|inhibitor| inhibitor.id)
            .collect();
        for id in ids {
            self.destroy(id);
        }
    }

    pub fn inhibitor(&self, id: IdleInhibitorId) -> Option<&IdleInhibitor> {
        self.inhibitors.get(&id)
    }

    pub fn inhibitors(&self) -> impl Iterator<Item = &IdleInhibitor> {
        self.inhibitors.values()
    }

    /// True when at least one active inhibitor keeps the session awake.
    pub fn is_inhibited(&self) -> bool {
        self.inhibitors.values().any(|inhibitor| inhibitor.active)
    }

    pub fn actions(&self) -> &[IdleInhibitAction] {
        &self.actions
    }

    pub fn take_actions(&mut self) -> Vec<IdleInhibitAction> {
        std::mem::take(&mut self.actions)
    }
}

// ---------------------------------------------------------------------------
// ext_idle_notifier_v1 / ext_idle_notification_v1
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct IdleNotificationId(pub u64);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IdlePhase {
    /// Timeout not yet elapsed since the last activity.
    Waiting,
    /// Session has been idle for at least the timeout.
    Idled,
    /// User activity resumed after being idle.
    Resumed,
    /// Notification object was destroyed.
    Destroyed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IdleNotification {
    pub id: IdleNotificationId,
    /// Optional seat name/identifier; `None` monitors all input.
    pub seat: Option<String>,
    /// Timeout in milliseconds.
    pub timeout_ms: u64,
    pub phase: IdlePhase,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdleMonitorAction {
    CreateNotification {
        id: IdleNotificationId,
        seat: Option<String>,
        timeout_ms: u64,
    },
    DestroyNotification { id: IdleNotificationId },
    NotifyActivity,
}

#[derive(Debug, Clone, Default)]
pub struct IdleMonitorState {
    next_id: u64,
    notifications: BTreeMap<IdleNotificationId, IdleNotification>,
    actions: Vec<IdleMonitorAction>,
    activity_count: u64,
}

impl IdleMonitorState {
    pub fn new() -> Self {
        Self {
            next_id: 1,
            notifications: BTreeMap::new(),
            actions: Vec::new(),
            activity_count: 0,
        }
    }

    /// Create an idle notification (`ext_idle_notifier_v1.get_idle_notification`).
    pub fn create_notification(
        &mut self,
        seat: Option<String>,
        timeout_ms: u64,
    ) -> IdleNotificationId {
        let id = IdleNotificationId(self.next_id);
        self.next_id += 1;
        self.notifications.insert(
            id,
            IdleNotification {
                id,
                seat: seat.clone(),
                timeout_ms,
                phase: IdlePhase::Waiting,
            },
        );
        self.actions.push(IdleMonitorAction::CreateNotification {
            id,
            seat,
            timeout_ms,
        });
        id
    }

    pub fn destroy_notification(&mut self, id: IdleNotificationId) -> bool {
        if let Some(notification) = self.notifications.get_mut(&id) {
            notification.phase = IdlePhase::Destroyed;
            self.notifications.remove(&id);
            self.actions
                .push(IdleMonitorAction::DestroyNotification { id });
            true
        } else {
            false
        }
    }

    /// Client tells the compositor about activity (tracked for resets).
    pub fn notify_activity(&mut self) {
        self.activity_count += 1;
        for notification in self.notifications.values_mut() {
            if notification.phase != IdlePhase::Destroyed {
                notification.phase = IdlePhase::Waiting;
            }
        }
        self.actions.push(IdleMonitorAction::NotifyActivity);
    }

    /// Compositor sends `idled`.
    pub fn idled(&mut self, id: IdleNotificationId) -> bool {
        if let Some(notification) = self.notifications.get_mut(&id) {
            notification.phase = IdlePhase::Idled;
            true
        } else {
            false
        }
    }

    /// Compositor sends `resumed`.
    pub fn resumed(&mut self, id: IdleNotificationId) -> bool {
        if let Some(notification) = self.notifications.get_mut(&id) {
            notification.phase = IdlePhase::Resumed;
            true
        } else {
            false
        }
    }

    pub fn notification(&self, id: IdleNotificationId) -> Option<&IdleNotification> {
        self.notifications.get(&id)
    }

    pub fn notifications(&self) -> impl Iterator<Item = &IdleNotification> {
        self.notifications.values()
    }

    pub fn is_idle(&self) -> bool {
        self.notifications
            .values()
            .any(|notification| notification.phase == IdlePhase::Idled)
    }

    pub fn activity_count(&self) -> u64 {
        self.activity_count
    }

    pub fn actions(&self) -> &[IdleMonitorAction] {
        &self.actions
    }

    pub fn take_actions(&mut self) -> Vec<IdleMonitorAction> {
        std::mem::take(&mut self.actions)
    }
}

// ---------------------------------------------------------------------------
// zwp_keyboard_shortcuts_inhibit_manager_v1
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ShortcutInhibitorId(pub u64);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShortcutInhibitor {
    pub id: ShortcutInhibitorId,
    /// Seat identifier; `None` means the default/primary seat.
    pub seat: Option<String>,
    pub surface: SurfaceId,
    /// True after the compositor sent `active`.
    pub active: bool,
    pub destroyed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShortcutInhibitAction {
    CreateInhibitor {
        id: ShortcutInhibitorId,
        seat: Option<String>,
        surface: SurfaceId,
    },
    DestroyInhibitor { id: ShortcutInhibitorId },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShortcutInhibitError {
    UnknownInhibitor(ShortcutInhibitorId),
    AlreadyInhibited { seat: Option<String>, surface: SurfaceId },
}

impl std::fmt::Display for ShortcutInhibitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ShortcutInhibitError::UnknownInhibitor(id) => {
                write!(f, "unknown shortcut inhibitor {}", id.0)
            }
            ShortcutInhibitError::AlreadyInhibited { seat, surface } => {
                write!(f, "surface {} already inhibits shortcuts", surface.0)?;
                if let Some(seat) = seat {
                    write!(f, " on seat {seat}")?;
                }
                Ok(())
            }
        }
    }
}

impl std::error::Error for ShortcutInhibitError {}

#[derive(Debug, Clone, Default)]
pub struct ShortcutInhibitState {
    next_id: u64,
    inhibitors: BTreeMap<ShortcutInhibitorId, ShortcutInhibitor>,
    actions: Vec<ShortcutInhibitAction>,
}

impl ShortcutInhibitState {
    pub fn new() -> Self {
        Self {
            next_id: 1,
            inhibitors: BTreeMap::new(),
            actions: Vec::new(),
        }
    }

    /// Request keyboard shortcut inhibition for a seat/surface pair.
    pub fn inhibit(
        &mut self,
        seat: Option<String>,
        surface: SurfaceId,
    ) -> Result<ShortcutInhibitorId, ShortcutInhibitError> {
        if self
            .inhibitors
            .values()
            .any(|inhibitor| !inhibitor.destroyed
                && inhibitor.surface == surface
                && inhibitor.seat == seat)
        {
            return Err(ShortcutInhibitError::AlreadyInhibited { seat, surface });
        }
        let id = ShortcutInhibitorId(self.next_id);
        self.next_id += 1;
        self.inhibitors.insert(
            id,
            ShortcutInhibitor {
                id,
                seat: seat.clone(),
                surface,
                active: false,
                destroyed: false,
            },
        );
        self.actions
            .push(ShortcutInhibitAction::CreateInhibitor {
                id,
                seat,
                surface,
            });
        Ok(id)
    }

    /// Compositor confirms the inhibitor is active.
    pub fn active(&mut self, id: ShortcutInhibitorId) -> Result<(), ShortcutInhibitError> {
        let inhibitor = self
            .inhibitors
            .get_mut(&id)
            .ok_or(ShortcutInhibitError::UnknownInhibitor(id))?;
        inhibitor.active = true;
        Ok(())
    }

    /// Compositor deactivates the inhibitor (`inactive`).
    pub fn inactive(&mut self, id: ShortcutInhibitorId) -> Result<(), ShortcutInhibitError> {
        let inhibitor = self
            .inhibitors
            .get_mut(&id)
            .ok_or(ShortcutInhibitError::UnknownInhibitor(id))?;
        inhibitor.active = false;
        Ok(())
    }

    pub fn destroy(&mut self, id: ShortcutInhibitorId) -> bool {
        if let Some(inhibitor) = self.inhibitors.get_mut(&id) {
            inhibitor.active = false;
            inhibitor.destroyed = true;
            self.inhibitors.remove(&id);
            self.actions
                .push(ShortcutInhibitAction::DestroyInhibitor { id });
            true
        } else {
            false
        }
    }

    /// Destroy inhibitors attached to a destroyed surface.
    pub fn surface_destroyed(&mut self, surface: SurfaceId) {
        let ids: Vec<ShortcutInhibitorId> = self
            .inhibitors
            .values()
            .filter(|inhibitor| inhibitor.surface == surface)
            .map(|inhibitor| inhibitor.id)
            .collect();
        for id in ids {
            self.destroy(id);
        }
    }

    pub fn inhibitor(&self, id: ShortcutInhibitorId) -> Option<&ShortcutInhibitor> {
        self.inhibitors.get(&id)
    }

    pub fn inhibitors(&self) -> impl Iterator<Item = &ShortcutInhibitor> {
        self.inhibitors.values()
    }

    pub fn surface_inhibited(&self, surface: SurfaceId) -> bool {
        self.inhibitors
            .values()
            .any(|inhibitor| inhibitor.surface == surface && inhibitor.active)
    }

    pub fn actions(&self) -> &[ShortcutInhibitAction] {
        &self.actions
    }

    pub fn take_actions(&mut self) -> Vec<ShortcutInhibitAction> {
        std::mem::take(&mut self.actions)
    }
}
