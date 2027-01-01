//! Pure-Rust `org.freedesktop.Notifications` server logic.
//!
//! The server owns notification ids, the in-memory store, expiry, action
//! invocation and closing semantics. D-Bus signal emission is abstracted by
//! [`NotificationTransport`]; tests use [`MemoryTransport`] and never touch a
//! session bus. The future zbus adapter implements the same contract on
//! `/org/freedesktop/Notifications`.

use std::collections::BTreeMap;
use std::collections::HashMap;

use super::mpris::VariantValue;

pub const NOTIFICATIONS_NAME: &str = "org.freedesktop.Notifications";
pub const NOTIFICATIONS_PATH: &str = "/org/freedesktop/Notifications";
pub const NOTIFICATIONS_INTERFACE: &str = "org.freedesktop.Notifications";
/// Server default timeout used when a client sends `-1` milliseconds.
pub const DEFAULT_TIMEOUT_MS: u64 = 5_000;

/// `NotificationClosed` reason values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CloseReason {
    Expired = 1,
    Dismissed = 2,
    ClosedByCall = 3,
    Undefined = 4,
}

impl CloseReason {
    pub fn as_u32(self) -> u32 {
        self as u32
    }

    pub fn from_u32(value: u32) -> Self {
        match value {
            1 => CloseReason::Expired,
            2 => CloseReason::Dismissed,
            3 => CloseReason::ClosedByCall,
            _ => CloseReason::Undefined,
        }
    }
}

/// Notification urgency hint.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Urgency {
    Low = 0,
    #[default]
    Normal = 1,
    Critical = 2,
}

impl Urgency {
    pub fn from_u8(value: u8) -> Self {
        match value {
            0 => Urgency::Low,
            2 => Urgency::Critical,
            _ => Urgency::Normal,
        }
    }
}

/// Incoming `Notify` call arguments.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct NotifyRequest {
    pub app_name: String,
    pub replaces_id: u32,
    pub app_icon: String,
    pub summary: String,
    pub body: String,
    /// `(action_key, label)` pairs; the key `"default"` is the default action.
    pub actions: Vec<(String, String)>,
    pub hints: BTreeMap<String, VariantValue>,
    /// Timeout in ms: `< 0` uses server default, `0` never expires.
    pub expire_timeout: i32,
}

/// Stored notification.
#[derive(Debug, Clone, PartialEq)]
pub struct NotificationRecord {
    pub id: u32,
    pub app_name: String,
    pub app_icon: String,
    pub summary: String,
    pub body: String,
    pub actions: Vec<(String, String)>,
    pub hints: BTreeMap<String, VariantValue>,
    pub created_ms: u64,
    /// Absolute expiry in ms, or `None` when it never expires.
    pub expires_at_ms: Option<u64>,
    pub urgency: Urgency,
    pub transient: bool,
    pub resident: bool,
    /// Freedesktop `desktop-entry` hint.
    pub desktop_entry: String,
    /// `image-path` / `image_data` hint rendered as a string path or URI.
    pub image: String,
    /// Placeholder text for an inline reply action, when advertised.
    pub inline_reply_placeholder: String,
    /// Whether the notification exposes an inline reply action.
    pub has_inline_reply: bool,
    /// `category` hint.
    pub category: String,
}

impl NotificationRecord {
    pub fn action_label(&self, key: &str) -> Option<&str> {
        self.actions
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, label)| label.as_str())
    }

    pub fn default_action(&self) -> Option<&str> {
        self.action_label("default")
    }

    /// The inline-reply action key (`inline-reply`) if present.
    pub fn inline_reply_action(&self) -> Option<&str> {
        self.actions
            .iter()
            .find(|(key, _)| key == "inline-reply" || key == "reply")
            .map(|(key, _)| key.as_str())
    }

    pub fn action_placeholder(&self, key: &str) -> Option<&str> {
        self.action_label(key)
    }

    /// Resolves a hint string value.
    pub fn hint_str(&self, key: &str) -> Option<&str> {
        self.hints.get(key).and_then(VariantValue::as_str)
    }

    /// Returns the urgency as the QML enum integer.
    pub fn urgency_u8(&self) -> u8 {
        self.urgency as u8
    }
}

/// D-Bus signals/events emitted by the server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotificationEvent {
    Closed { id: u32, reason: CloseReason },
    ActionInvoked { id: u32, action: String },
    ActivationToken { id: u32, token: String },
}

/// Injectable transport for outgoing D-Bus signals.
pub trait NotificationTransport {
    fn emit_closed(&mut self, id: u32, reason: CloseReason);
    fn emit_action_invoked(&mut self, id: u32, action: &str);
    fn activation_token(&self, id: u32) -> Option<String>;
}

/// Recording transport used by tests and headless shells.
#[derive(Debug, Default)]
pub struct MemoryTransport {
    pub events: Vec<NotificationEvent>,
}

impl MemoryTransport {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn take_events(&mut self) -> Vec<NotificationEvent> {
        std::mem::take(&mut self.events)
    }
}

impl NotificationTransport for MemoryTransport {
    fn emit_closed(&mut self, id: u32, reason: CloseReason) {
        self.events.push(NotificationEvent::Closed { id, reason });
    }

    fn emit_action_invoked(&mut self, id: u32, action: &str) {
        self.events.push(NotificationEvent::ActionInvoked { id, action: action.to_string() });
    }

    fn activation_token(&self, id: u32) -> Option<String> {
        Some(format!("kani-token-{id}"))
    }
}

/// In-memory notification server model.
pub struct NotificationServer<T: NotificationTransport = MemoryTransport> {
    capabilities: Vec<String>,
    notifications: HashMap<u32, NotificationRecord>,
    next_id: u32,
    default_timeout_ms: u64,
    transport: T,
}

impl<T: NotificationTransport> NotificationServer<T> {
    pub fn new(transport: T) -> Self {
        Self {
            capabilities: vec![
                "body".into(),
                "body-markup".into(),
                "body-hyperlinks".into(),
                "body-images".into(),
                "icon-static".into(),
                "actions".into(),
                "action-icons".into(),
                "inline-reply".into(),
                "persistence".into(),
            ],
            notifications: HashMap::new(),
            next_id: 1,
            default_timeout_ms: DEFAULT_TIMEOUT_MS,
            transport,
        }
    }

    pub fn set_default_timeout_ms(&mut self, ms: u64) {
        self.default_timeout_ms = ms;
    }

    pub fn capabilities(&self) -> &[String] {
        &self.capabilities
    }

    /// `GetServerInformation`: `(name, vendor, version, spec_version)`.
    pub fn server_information(&self) -> (&'static str, &'static str, &'static str, &'static str) {
        ("kani", "kani", env!("CARGO_PKG_VERSION"), "1.2")
    }

    /// Updates advertised capabilities; optionally keeps live notifications
    /// (reload) or expires them (fresh server generation).
    pub fn start(&mut self, capabilities: &[String], keep: bool) {
        self.capabilities = capabilities.to_vec();
        if !keep {
            let ids: Vec<u32> = self.notifications.keys().copied().collect();
            for id in ids {
                self.close(id, CloseReason::Expired);
            }
        }
    }

    pub fn transport(&self) -> &T {
        &self.transport
    }

    pub fn transport_mut(&mut self) -> &mut T {
        &mut self.transport
    }

    pub fn notifications(&self) -> impl Iterator<Item = &NotificationRecord> {
        self.notifications.values()
    }

    pub fn len(&self) -> usize {
        self.notifications.len()
    }

    pub fn is_empty(&self) -> bool {
        self.notifications.is_empty()
    }

    pub fn get(&self, id: u32) -> Option<&NotificationRecord> {
        self.notifications.get(&id)
    }

    fn alloc_id(&mut self) -> u32 {
        let start = self.next_id.max(1);
        let mut id = start;
        while id == 0 || self.notifications.contains_key(&id) {
            id = id.wrapping_add(1);
            if id == 0 {
                id = 1;
            }
        }
        self.next_id = id.wrapping_add(1);
        id
    }

    /// Handles a `Notify` call; returns the notification id.
    pub fn notify(&mut self, request: NotifyRequest, now_ms: u64) -> u32 {
        let id = if request.replaces_id != 0 && self.notifications.contains_key(&request.replaces_id) {
            let id = request.replaces_id;
            self.transport.emit_closed(id, CloseReason::ClosedByCall);
            id
        } else if request.replaces_id != 0 {
            // Replacing an unknown id allocates a fresh one per spec.
            self.alloc_id()
        } else {
            self.alloc_id()
        };
        let timeout_ms = if request.expire_timeout < 0 {
            Some(self.default_timeout_ms)
        } else if request.expire_timeout == 0 {
            None
        } else {
            Some(request.expire_timeout as u64)
        };
        let expires_at_ms = timeout_ms.map(|t| now_ms.saturating_add(t));
        let urgency = request
            .hints
            .get("urgency")
            .and_then(VariantValue::as_i64)
            .map(|v| Urgency::from_u8(v as u8))
            .unwrap_or(Urgency::Normal);
        let transient = request
            .hints
            .get("transient")
            .and_then(VariantValue::as_bool)
            .unwrap_or(false);
        let resident = request
            .hints
            .get("resident")
            .and_then(VariantValue::as_bool)
            .unwrap_or(false);
        let desktop_entry = request
            .hints
            .get("desktop-entry")
            .or_else(|| request.hints.get("desktop_entry"))
            .and_then(VariantValue::as_str)
            .unwrap_or_default()
            .to_string();
        let image = request
            .hints
            .get("image-path")
            .or_else(|| request.hints.get("image_path"))
            .or_else(|| request.hints.get("image-data"))
            .or_else(|| request.hints.get("image_data"))
            .and_then(VariantValue::as_str)
            .unwrap_or_default()
            .to_string();
        let category = request
            .hints
            .get("category")
            .and_then(VariantValue::as_str)
            .unwrap_or_default()
            .to_string();
        let has_inline_reply = request
            .actions
            .iter()
            .any(|(key, _)| key == "inline-reply" || key == "reply")
            || request
                .hints
                .get("inline-reply")
                .and_then(VariantValue::as_bool)
                .unwrap_or(false);
        let inline_reply_placeholder = request
            .hints
            .get("inline-reply-placeholder")
            .or_else(|| request.hints.get("x-kde-reply-placeholder-text"))
            .and_then(VariantValue::as_str)
            .map(str::to_string)
            .or_else(|| {
                request
                    .actions
                    .iter()
                    .find(|(key, _)| key == "inline-reply" || key == "reply")
                    .map(|(_, label)| label.clone())
            })
            .unwrap_or_default();
        self.notifications.insert(
            id,
            NotificationRecord {
                id,
                app_name: request.app_name,
                app_icon: request.app_icon,
                summary: request.summary,
                body: request.body,
                actions: request.actions,
                hints: request.hints,
                created_ms: now_ms,
                expires_at_ms,
                urgency,
                transient,
                resident,
                desktop_entry,
                image,
                inline_reply_placeholder,
                has_inline_reply,
                category,
            },
        );
        id
    }

    /// Closes a notification, emitting `NotificationClosed`.
    pub fn close(&mut self, id: u32, reason: CloseReason) -> bool {
        if self.notifications.remove(&id).is_none() {
            return false;
        }
        self.transport.emit_closed(id, reason);
        true
    }

    /// `CloseNotification` from a client.
    pub fn close_by_client(&mut self, id: u32) -> bool {
        self.close(id, CloseReason::ClosedByCall)
    }

    /// Expires notifications whose timeout elapsed at `now_ms`; returns
    /// expired ids in deterministic order.
    pub fn expire(&mut self, now_ms: u64) -> Vec<u32> {
        let mut expired: Vec<u32> = self
            .notifications
            .iter()
            .filter(|(_, record)| record.expires_at_ms.is_some_and(|at| at <= now_ms))
            .map(|(id, _)| *id)
            .collect();
        expired.sort_unstable();
        for id in &expired {
            self.close(*id, CloseReason::Expired);
        }
        expired
    }

    /// Handles an action invocation for a notification. The `"default"`
    /// action emits `ActionInvoked` and dismisses the notification; other
    /// actions emit `ActionInvoked` and leave it open unless the action does
    /// not exist. Inline-reply actions also accept a reply payload via
    /// [`Self::invoke_reply`].
    pub fn invoke_action(&mut self, id: u32, action: &str) -> bool {
        let Some(record) = self.notifications.get(&id) else {
            return false;
        };
        let label = record.action_label(action);
        let known_key = label.is_some()
            || (record.has_inline_reply && (action == "inline-reply" || action == "reply"));
        if !known_key {
            return false;
        }
        self.transport.emit_action_invoked(id, action);
        if action == "default" {
            self.close(id, CloseReason::Dismissed);
        }
        true
    }

    /// Invokes the inline reply action with a reply string. Returns false when
    /// the notification has no inline reply or has already vanished.
    pub fn invoke_reply(&mut self, id: u32, reply: &str) -> bool {
        let Some(record) = self.notifications.get(&id) else {
            return false;
        };
        if !record.has_inline_reply {
            return false;
        }
        let action = record
            .inline_reply_action()
            .unwrap_or("inline-reply")
            .to_string();
        self.transport.emit_action_invoked(id, &action);
        // Keep the notification open unless the server explicitly closes it;
        // store the last reply payload in hints for UI observers.
        if let Some(record) = self.notifications.get_mut(&id) {
            record.hints.insert(
                "inline-reply-text".into(),
                VariantValue::String(reply.to_string()),
            );
        }
        true
    }

    /// Emits an activation token (XDG activation) for an existing notification.
    pub fn emit_activation_token(&mut self, id: u32) -> Option<String> {
        if !self.notifications.contains_key(&id) {
            return None;
        }
        let token = self.transport.activation_token(id)?;
        self.transport.emit_closed(id, CloseReason::Undefined);
        Some(token)
    }

    /// Emits an activation token signal without closing the notification
    /// (matches the daemon's explicit activation-token path).
    pub fn emit_activation_token_signal(&mut self, id: u32) -> Option<String> {
        if !self.notifications.contains_key(&id) {
            return None;
        }
        self.transport.activation_token(id)
    }

    /// Returns the close reason as the QML enum integer.
    pub fn close_reason(reason: CloseReason) -> u32 {
        reason.as_u32()
    }
}

impl NotificationServer<MemoryTransport> {
    pub fn in_memory() -> Self {
        Self::new(MemoryTransport::new())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(summary: &str) -> NotifyRequest {
        NotifyRequest {
            app_name: "test".into(),
            summary: summary.into(),
            expire_timeout: 1000,
            ..NotifyRequest::default()
        }
    }

    #[test]
    fn notify_allocates_ids_and_stores_fields() {
        let mut server = NotificationServer::in_memory();
        let id1 = server.notify(request("one"), 100);
        let id2 = server.notify(request("two"), 100);
        assert_eq!(id1, 1);
        assert_eq!(id2, 2);
        assert_eq!(server.len(), 2);
        let record = server.get(id1).unwrap();
        assert_eq!(record.summary, "one");
        assert_eq!(record.expires_at_ms, Some(1100));
        assert_eq!(record.app_name, "test");
    }

    #[test]
    fn timeout_zero_never_expires_and_negative_uses_default() {
        let mut server = NotificationServer::in_memory();
        server.set_default_timeout_ms(2500);
        let mut never = request("never");
        never.expire_timeout = 0;
        let id_never = server.notify(never, 0);
        assert_eq!(server.get(id_never).unwrap().expires_at_ms, None);

        let mut default = request("default");
        default.expire_timeout = -1;
        let id_default = server.notify(default, 1000);
        assert_eq!(server.get(id_default).unwrap().expires_at_ms, Some(3500));
        assert!(server.expire(3499).is_empty());
        assert_eq!(server.expire(3500), vec![id_default]);
        assert!(server.get(id_never).is_some());
    }

    #[test]
    fn replace_reuses_id_and_emits_closed_reason_3() {
        let mut server = NotificationServer::in_memory();
        let id = server.notify(request("first"), 0);
        let mut replacement = request("second");
        replacement.replaces_id = id;
        let new_id = server.notify(replacement, 10);
        assert_eq!(new_id, id);
        assert_eq!(server.len(), 1);
        assert_eq!(server.get(id).unwrap().summary, "second");
        assert_eq!(
            server.transport_mut().take_events(),
            vec![NotificationEvent::Closed { id, reason: CloseReason::ClosedByCall }]
        );
    }

    #[test]
    fn replacing_unknown_id_allocates_fresh_id() {
        let mut server = NotificationServer::in_memory();
        let mut req = request("fresh");
        req.replaces_id = 99;
        let id = server.notify(req, 0);
        assert_ne!(id, 99);
        assert_eq!(server.len(), 1);
    }

    #[test]
    fn close_emits_notification_closed_once() {
        let mut server = NotificationServer::in_memory();
        let id = server.notify(request("x"), 0);
        assert!(server.close_by_client(id));
        assert!(!server.close_by_client(id));
        assert!(server.is_empty());
        assert_eq!(
            server.transport_mut().take_events(),
            vec![NotificationEvent::Closed { id, reason: CloseReason::ClosedByCall }]
        );
    }

    #[test]
    fn actions_invoke_and_default_closes() {
        let mut server = NotificationServer::in_memory();
        let mut req = request("actionable");
        req.actions = vec![("default".into(), "Open".into()), ("reply".into(), "Reply".into())];
        let id = server.notify(req, 0);
        assert!(!server.invoke_action(id, "missing"));
        assert!(server.invoke_action(id, "reply"));
        assert!(server.get(id).is_some());
        assert!(server.invoke_action(id, "default"));
        assert!(server.get(id).is_none());
        assert_eq!(
            server.transport_mut().take_events(),
            vec![
                NotificationEvent::ActionInvoked { id, action: "reply".into() },
                NotificationEvent::ActionInvoked { id, action: "default".into() },
                NotificationEvent::Closed { id, reason: CloseReason::Dismissed },
            ]
        );
    }

    #[test]
    fn start_keep_or_expire_and_hints() {
        let mut server = NotificationServer::in_memory();
        let mut req = request("urgent");
        req.hints.insert("urgency".into(), VariantValue::Int(2));
        req.hints.insert("transient".into(), VariantValue::Bool(true));
        let id = server.notify(req, 0);
        assert_eq!(server.get(id).unwrap().urgency, Urgency::Critical);
        assert!(server.get(id).unwrap().transient);
        server.start(&["body".into()], true);
        assert_eq!(server.len(), 1);
        server.start(&["body".into(), "actions".into()], false);
        assert!(server.is_empty());
        assert_eq!(server.capabilities(), ["body", "actions"]);
        assert_eq!(
            server.transport_mut().take_events(),
            vec![NotificationEvent::Closed { id, reason: CloseReason::Expired }]
        );
        let (name, vendor, version, spec) = server.server_information();
        assert_eq!(name, "kani");
        assert_eq!(vendor, "kani");
        assert!(!version.is_empty());
        assert_eq!(spec, "1.2");
    }

    #[test]
    fn activation_token_is_emitted_for_live_notifications() {
        let mut server = NotificationServer::in_memory();
        let id = server.notify(request("token"), 0);
        assert_eq!(server.emit_activation_token(id).as_deref(), Some("kani-token-1"));
        assert!(server.emit_activation_token(999).is_none());
    }
}
