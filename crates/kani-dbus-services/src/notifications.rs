//! `org.freedesktop.Notifications` server built on the pure
//! `kani_shell::services::notifications::NotificationServer` model.
//!
//! [`NotificationHandler`] contains all mutable logic and is testable without a
//! bus. [`NotificationDaemon::start`] registers the zbus interface object and
//! claims the well-known name on the caller-supplied (normally isolated)
//! connection.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

use kani_shell::services::notifications::{
    CloseReason, NotificationEvent, NotificationRecord, NotificationServer, NotificationTransport,
    NotifyRequest,
};
use zbus::object_server::SignalEmitter;
use zbus::zvariant::OwnedValue;

use crate::convert::owned_map_to_variants;
use crate::{Error, Result};

pub use kani_shell::services::notifications::{
    NOTIFICATIONS_INTERFACE, NOTIFICATIONS_NAME, NOTIFICATIONS_PATH,
};

/// Compatibility alias for callers that name D-Bus notifications "signals".
pub type NotificationDaemonSignal = NotificationEvent;

/// In-memory transport that queues D-Bus signals in emission order.
#[derive(Clone, Default)]
struct QueueTransport {
    queue: Arc<Mutex<Vec<NotificationEvent>>>,
}

impl NotificationTransport for QueueTransport {
    fn emit_closed(&mut self, id: u32, reason: CloseReason) {
        self.queue
            .lock()
            .expect("notification event queue poisoned")
            .push(NotificationEvent::Closed { id, reason });
    }

    fn emit_action_invoked(&mut self, id: u32, action: &str) {
        self.queue
            .lock()
            .expect("notification event queue poisoned")
            .push(NotificationEvent::ActionInvoked {
                id,
                action: action.to_string(),
            });
    }

    fn activation_token(&self, id: u32) -> Option<String> {
        Some(format!("kani-token-{id}"))
    }
}

/// Pure in-memory notifications handler.
pub struct NotificationHandler {
    server: NotificationServer<QueueTransport>,
    queue: Arc<Mutex<Vec<NotificationEvent>>>,
    keep_on_reload: bool,
}

impl NotificationHandler {
    /// Creates a handler with the default capabilities and the given
    /// `keepOnReload` setting.
    pub fn new(keep_on_reload: bool) -> Self {
        let queue = Arc::new(Mutex::new(Vec::new()));
        let transport = QueueTransport {
            queue: queue.clone(),
        };
        Self {
            server: NotificationServer::new(transport),
            queue,
            keep_on_reload,
        }
    }

    pub fn with_keep_on_reload(keep_on_reload: bool) -> Self {
        Self::new(keep_on_reload)
    }

    pub fn keep_on_reload(&self) -> bool {
        self.keep_on_reload
    }

    pub fn capabilities(&self) -> Vec<String> {
        self.server.capabilities().to_vec()
    }

    pub fn server_information(&self) -> (&'static str, &'static str, &'static str, &'static str) {
        self.server.server_information()
    }

    pub fn notifications(&self) -> Vec<NotificationRecord> {
        self.server.notifications().cloned().collect()
    }

    pub fn len(&self) -> usize {
        self.server.len()
    }

    pub fn is_empty(&self) -> bool {
        self.server.is_empty()
    }

    pub fn get(&self, id: u32) -> Option<&NotificationRecord> {
        self.server.get(id)
    }

    /// Earliest absolute expiry timestamp among live notifications, if any.
    pub fn next_expiry_ms(&self) -> Option<u64> {
        self.server
            .notifications()
            .filter_map(|record| record.expires_at_ms)
            .min()
    }

    /// Handles a `Notify` request; returns the assigned notification id.
    pub fn notify(&mut self, request: NotifyRequest, now_ms: u64) -> u32 {
        self.server.notify(request, now_ms)
    }

    /// Handles `CloseNotification` from a client.
    pub fn close_by_client(&mut self, id: u32) -> bool {
        self.server.close_by_client(id)
    }

    /// Closes a notification from the UI, using the dismissed reason.
    pub fn dismiss(&mut self, id: u32) -> bool {
        self.server.close(id, CloseReason::Dismissed)
    }

    /// Expires notifications whose timeout elapsed; returns expired ids.
    pub fn expire(&mut self, now_ms: u64) -> Vec<u32> {
        self.server.expire(now_ms)
    }

    /// Invokes a notification action. The default action also dismisses it.
    pub fn invoke_action(&mut self, id: u32, action: &str) -> bool {
        self.server.invoke_action(id, action)
    }

    /// Invokes an inline reply action with the supplied text.
    pub fn invoke_reply(&mut self, id: u32, reply: &str) -> bool {
        self.server.invoke_reply(id, reply)
    }

    /// Generates and records the XDG activation token signal for a live
    /// notification.
    pub fn emit_activation_token(&mut self, id: u32) -> Option<String> {
        if self.server.get(id).is_none() {
            return None;
        }
        let token = self
            .server
            .transport()
            .activation_token(id)?;
        self.queue
            .lock()
            .expect("notification event queue poisoned")
            .push(NotificationEvent::ActivationToken {
                id,
                token: token.clone(),
            });
        Some(token)
    }

    /// Emits the activation token signal with a caller-provided token.
    pub fn emit_activation_token_with(&mut self, id: u32, token: String) -> bool {
        if self.server.get(id).is_none() {
            return false;
        }
        self.queue
            .lock()
            .expect("notification event queue poisoned")
            .push(NotificationEvent::ActivationToken { id, token });
        true
    }

    /// Applies reload semantics: when `keep_on_reload` is true live
    /// notifications survive the generation change; otherwise they are closed
    /// with [`CloseReason::Expired`].
    pub fn reload(&mut self, keep_on_reload: bool) {
        self.keep_on_reload = keep_on_reload;
        let capabilities = self.server.capabilities().to_vec();
        self.server.start(&capabilities, keep_on_reload);
    }

    /// Reload with an explicit capability set.
    pub fn reload_with_capabilities(&mut self, capabilities: &[String], keep_on_reload: bool) {
        self.keep_on_reload = keep_on_reload;
        self.server.start(capabilities, keep_on_reload);
    }

    /// Drains queued outgoing signals in emission order.
    pub fn drain_events(&mut self) -> Vec<NotificationEvent> {
        let mut queue = self.queue.lock().expect("notification event queue poisoned");
        std::mem::take(&mut *queue)
    }

    /// Peek at queued signals without draining them.
    pub fn pending_events(&self) -> Vec<NotificationEvent> {
        self.queue
            .lock()
            .expect("notification event queue poisoned")
            .clone()
    }
}

impl Default for NotificationHandler {
    fn default() -> Self {
        Self::new(false)
    }
}

fn actions_from_flat(actions: Vec<String>) -> Vec<(String, String)> {
    actions
        .chunks_exact(2)
        .map(|pair| (pair[0].clone(), pair[1].clone()))
        .collect()
}

fn hints_from_owned(hints: &HashMap<String, OwnedValue>) -> BTreeMap<String, kani_shell::services::mpris::VariantValue> {
    owned_map_to_variants(hints)
}

#[allow(clippy::too_many_arguments)]
fn notify_request_from_flat(
    app_name: String,
    replaces_id: u32,
    app_icon: String,
    summary: String,
    body: String,
    actions: Vec<String>,
    hints: &HashMap<String, OwnedValue>,
    expire_timeout: i32,
) -> NotifyRequest {
    NotifyRequest {
        app_name,
        replaces_id,
        app_icon,
        summary,
        body,
        actions: actions_from_flat(actions),
        hints: hints_from_owned(hints),
        expire_timeout,
    }
}

/// zbus interface object registered at `/org/freedesktop/Notifications`.
pub struct NotificationsInterface {
    handler: Arc<Mutex<NotificationHandler>>,
}

impl NotificationsInterface {
    pub fn new(handler: Arc<Mutex<NotificationHandler>>) -> Self {
        Self { handler }
    }
}

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl NotificationsInterface {
    #[allow(clippy::too_many_arguments)]
    async fn notify(
        &self,
        app_name: String,
        replaces_id: u32,
        app_icon: String,
        summary: String,
        body: String,
        actions: Vec<String>,
        hints: HashMap<String, OwnedValue>,
        expire_timeout: i32,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> zbus::fdo::Result<u32> {
        let request = notify_request_from_flat(
            app_name,
            replaces_id,
            app_icon,
            summary,
            body,
            actions,
            &hints,
            expire_timeout,
        );
        let (id, events) = {
            let mut handler = self
                .handler
                .lock()
                .expect("notification handler lock poisoned");
            let id = handler.notify(request, crate::now_ms());
            let events = handler.drain_events();
            (id, events)
        };
        emit_events(&emitter, events)
            .await
            .map_err(|e| zbus::fdo::Error::Failed(e.to_string()))?;
        Ok(id)
    }

    async fn close_notification(
        &self,
        id: u32,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> zbus::fdo::Result<()> {
        let events = {
            let mut handler = self
                .handler
                .lock()
                .expect("notification handler lock poisoned");
            handler.close_by_client(id);
            handler.drain_events()
        };
        emit_events(&emitter, events)
            .await
            .map_err(|e| zbus::fdo::Error::Failed(e.to_string()))?;
        Ok(())
    }

    async fn get_capabilities(&self) -> zbus::fdo::Result<Vec<String>> {
        Ok(self
            .handler
            .lock()
            .expect("notification handler lock poisoned")
            .capabilities())
    }

    async fn get_server_information(
        &self,
    ) -> zbus::fdo::Result<(String, String, String, String)> {
        let (name, vendor, version, spec) = self
            .handler
            .lock()
            .expect("notification handler lock poisoned")
            .server_information();
        Ok((
            name.to_string(),
            vendor.to_string(),
            version.to_string(),
            spec.to_string(),
        ))
    }

    #[zbus(signal)]
    async fn notification_closed(
        emitter: &SignalEmitter<'_>,
        id: u32,
        reason: u32,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn action_invoked(
        emitter: &SignalEmitter<'_>,
        id: u32,
        action: &str,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn activation_token(
        emitter: &SignalEmitter<'_>,
        id: u32,
        token: &str,
    ) -> zbus::Result<()>;
}

async fn emit_events(emitter: &SignalEmitter<'_>, events: Vec<NotificationEvent>) -> zbus::Result<()> {
    for event in events {
        match event {
            NotificationEvent::Closed { id, reason } => {
                NotificationsInterface::notification_closed(emitter, id, reason.as_u32()).await?;
            }
            NotificationEvent::ActionInvoked { id, action } => {
                NotificationsInterface::action_invoked(emitter, id, &action).await?;
            }
            NotificationEvent::ActivationToken { id, token } => {
                NotificationsInterface::activation_token(emitter, id, &token).await?;
            }
        }
    }
    Ok(())
}

/// Notification server handle bound to one D-Bus connection.
#[derive(Clone)]
pub struct NotificationDaemon {
    connection: zbus::Connection,
    handler: Arc<Mutex<NotificationHandler>>,
}

impl NotificationDaemon {
    /// Registers `/org/freedesktop/Notifications` and claims
    /// `org.freedesktop.Notifications` on the supplied connection.
    ///
    /// The daemon never opens a connection itself; callers should pass an
    /// isolated connection in tests. The name is requested with `DoNotQueue`
    /// only (without `ReplaceExisting`) so an existing live notification
    /// daemon is never stolen.
    pub async fn start(connection: zbus::Connection) -> Result<Self> {
        Self::start_with(connection, false).await
    }

    /// Same as [`Self::start`] with an explicit initial `keepOnReload` setting.
    pub async fn start_with(connection: zbus::Connection, keep_on_reload: bool) -> Result<Self> {
        let handler = Arc::new(Mutex::new(NotificationHandler::new(keep_on_reload)));
        let interface = NotificationsInterface::new(handler.clone());
        connection
            .object_server()
            .at(NOTIFICATIONS_PATH, interface)
            .await?;
        let flags = zbus::fdo::RequestNameFlags::DoNotQueue.into();
        let reply = match connection
            .request_name_with_flags(NOTIFICATIONS_NAME, flags)
            .await
        {
            Ok(reply) => reply,
            Err(zbus::Error::NameTaken) => {
                let _ = connection
                    .object_server()
                    .remove::<NotificationsInterface, _>(NOTIFICATIONS_PATH)
                    .await;
                return Err(Error::NameTaken(NOTIFICATIONS_NAME.to_string()));
            }
            Err(err) => {
                let _ = connection
                    .object_server()
                    .remove::<NotificationsInterface, _>(NOTIFICATIONS_PATH)
                    .await;
                return Err(err.into());
            }
        };
        match reply {
            zbus::fdo::RequestNameReply::PrimaryOwner
            | zbus::fdo::RequestNameReply::AlreadyOwner => {}
            other => {
                let _ = connection
                    .object_server()
                    .remove::<NotificationsInterface, _>(NOTIFICATIONS_PATH)
                    .await;
                return Err(Error::NameTaken(format!(
                    "{NOTIFICATIONS_NAME} ({other})"
                )));
            }
        }
        Ok(Self {
            connection,
            handler,
        })
    }

    /// Blocking convenience wrapper around [`Self::start`].
    pub fn start_blocking(connection: zbus::Connection) -> Result<Self> {
        zbus::block_on(Self::start(connection))
    }

    pub fn connection(&self) -> &zbus::Connection {
        &self.connection
    }

    pub fn handler(&self) -> Arc<Mutex<NotificationHandler>> {
        self.handler.clone()
    }

    pub fn capabilities(&self) -> Vec<String> {
        self.handler
            .lock()
            .expect("notification handler lock poisoned")
            .capabilities()
    }

    pub fn keep_on_reload(&self) -> bool {
        self.handler
            .lock()
            .expect("notification handler lock poisoned")
            .keep_on_reload()
    }

    pub fn notifications(&self) -> Vec<NotificationRecord> {
        self.handler
            .lock()
            .expect("notification handler lock poisoned")
            .notifications()
    }

    /// Earliest expiry timestamp, useful for scheduling [`Self::expire`].
    pub fn next_expiry_ms(&self) -> Option<u64> {
        self.handler
            .lock()
            .expect("notification handler lock poisoned")
            .next_expiry_ms()
    }

    fn emitter(&self) -> Result<SignalEmitter<'static>> {
        Ok(SignalEmitter::new(&self.connection, NOTIFICATIONS_PATH)?.to_owned())
    }

    /// Drains queued signals from the handler and emits them on the bus.
    pub async fn flush_signals(&self) -> Result<()> {
        let events = {
            let mut handler = self
                .handler
                .lock()
                .expect("notification handler lock poisoned");
            handler.drain_events()
        };
        if events.is_empty() {
            return Ok(());
        }
        let emitter = self.emitter()?;
        emit_events(&emitter, events).await?;
        Ok(())
    }

    /// Closes a notification from the UI/daemon side.
    pub async fn dismiss(&self, id: u32) -> Result<bool> {
        let closed = {
            let mut handler = self
                .handler
                .lock()
                .expect("notification handler lock poisoned");
            let closed = handler.dismiss(id);
            let events = handler.drain_events();
            drop(handler);
            (closed, events)
        };
        let (closed, events) = closed;
        if !events.is_empty() {
            let emitter = self.emitter()?;
            emit_events(&emitter, events).await?;
        }
        Ok(closed)
    }

    /// Expires notifications whose timeout elapsed at `now_ms`.
    ///
    /// Call this from the shell event loop/timer; the daemon does not spawn an
    /// implicit timer.
    pub async fn expire(&self, now_ms: u64) -> Result<Vec<u32>> {
        let (expired, events) = {
            let mut handler = self
                .handler
                .lock()
                .expect("notification handler lock poisoned");
            let expired = handler.expire(now_ms);
            let events = handler.drain_events();
            (expired, events)
        };
        if !events.is_empty() {
            let emitter = self.emitter()?;
            emit_events(&emitter, events).await?;
        }
        Ok(expired)
    }

    /// Invokes an action on a notification.
    pub async fn invoke_action(&self, id: u32, action: &str) -> Result<bool> {
        let (invoked, events) = {
            let mut handler = self
                .handler
                .lock()
                .expect("notification handler lock poisoned");
            let invoked = handler.invoke_action(id, action);
            let events = handler.drain_events();
            (invoked, events)
        };
        if !events.is_empty() {
            let emitter = self.emitter()?;
            emit_events(&emitter, events).await?;
        }
        Ok(invoked)
    }

    /// Invokes the inline-reply action with a reply payload.
    pub async fn invoke_reply(&self, id: u32, reply: &str) -> Result<bool> {
        let (invoked, events) = {
            let mut handler = self
                .handler
                .lock()
                .expect("notification handler lock poisoned");
            let invoked = handler.invoke_reply(id, reply);
            let events = handler.drain_events();
            (invoked, events)
        };
        if !events.is_empty() {
            let emitter = self.emitter()?;
            emit_events(&emitter, events).await?;
        }
        Ok(invoked)
    }

    /// Emits the `ActivationToken` signal for a live notification.
    pub async fn emit_activation_token(&self, id: u32) -> Result<Option<String>> {
        let (token, events) = {
            let mut handler = self
                .handler
                .lock()
                .expect("notification handler lock poisoned");
            let token = handler.emit_activation_token(id);
            let events = handler.drain_events();
            (token, events)
        };
        if !events.is_empty() {
            let emitter = self.emitter()?;
            emit_events(&emitter, events).await?;
        }
        Ok(token)
    }

    /// Applies `keepOnReload` semantics and emits any close signals.
    pub async fn reload(&self, keep_on_reload: bool) -> Result<()> {
        let events = {
            let mut handler = self
                .handler
                .lock()
                .expect("notification handler lock poisoned");
            handler.reload(keep_on_reload);
            handler.drain_events()
        };
        if !events.is_empty() {
            let emitter = self.emitter()?;
            emit_events(&emitter, events).await?;
        }
        Ok(())
    }

    /// Releases the well-known name and unregisters the interface object.
    pub async fn release(&self) -> Result<()> {
        let _ = self.connection.release_name(NOTIFICATIONS_NAME).await;
        let _ = self
            .connection
            .object_server()
            .remove::<NotificationsInterface, _>(NOTIFICATIONS_PATH)
            .await;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kani_shell::services::mpris::VariantValue;

    fn request(summary: &str) -> NotifyRequest {
        NotifyRequest {
            app_name: "app".into(),
            app_icon: "icon".into(),
            summary: summary.into(),
            body: "body".into(),
            expire_timeout: 1000,
            ..NotifyRequest::default()
        }
    }

    #[test]
    fn handler_notify_replace_close_and_events() {
        let mut handler = NotificationHandler::new(false);
        assert_eq!(
            handler.server_information(),
            ("kani", "kani", env!("CARGO_PKG_VERSION"), "1.2")
        );
        assert!(handler.capabilities().iter().any(|c| c == "actions"));

        let id1 = handler.notify(request("first"), 100);
        assert_eq!(id1, 1);
        assert!(handler.get(id1).is_some());
        assert!(handler.drain_events().is_empty());

        let mut replacement = request("second");
        replacement.replaces_id = id1;
        let id2 = handler.notify(replacement, 200);
        assert_eq!(id2, id1);
        assert_eq!(
            handler.drain_events(),
            vec![NotificationEvent::Closed {
                id: id1,
                reason: CloseReason::ClosedByCall
            }]
        );
        assert_eq!(handler.get(id1).unwrap().summary, "second");

        assert!(handler.close_by_client(id1));
        assert!(!handler.close_by_client(id1));
        assert!(handler.is_empty());
        assert_eq!(
            handler.drain_events(),
            vec![NotificationEvent::Closed {
                id: id1,
                reason: CloseReason::ClosedByCall
            }]
        );
    }

    #[test]
    fn handler_expiry_and_actions() {
        let mut handler = NotificationHandler::new(false);
        let mut req = request("actionable");
        req.actions = vec![
            ("default".into(), "Open".into()),
            ("reply".into(), "Reply".into()),
        ];
        req.expire_timeout = 500;
        let id = handler.notify(req, 1000);
        assert!(handler.invoke_action(id, "missing") == false);
        assert!(handler.invoke_action(id, "reply"));
        assert!(handler.get(id).is_some());
        assert!(handler.invoke_action(id, "default"));
        assert!(handler.get(id).is_none());
        assert_eq!(
            handler.drain_events(),
            vec![
                NotificationEvent::ActionInvoked {
                    id,
                    action: "reply".into()
                },
                NotificationEvent::ActionInvoked {
                    id,
                    action: "default".into()
                },
                NotificationEvent::Closed {
                    id,
                    reason: CloseReason::Dismissed
                },
            ]
        );

        let expire_id = handler.notify(request("expiring"), 100);
        assert!(handler.expire(1099).is_empty());
        assert_eq!(handler.expire(1100), vec![expire_id]);
        assert_eq!(
            handler.drain_events(),
            vec![NotificationEvent::Closed {
                id: expire_id,
                reason: CloseReason::Expired
            }]
        );
    }

    #[test]
    fn handler_hints_urgency_transient_and_activation_token() {
        let mut handler = NotificationHandler::new(false);
        let mut req = request("urgent");
        req.hints.insert("urgency".into(), VariantValue::UInt(2));
        req.hints.insert("transient".into(), VariantValue::Bool(true));
        let id = handler.notify(req, 0);
        let record = handler.get(id).unwrap();
        assert_eq!(
            record.urgency,
            kani_shell::services::notifications::Urgency::Critical
        );
        assert!(record.transient);
        assert_eq!(
            handler.emit_activation_token(id).as_deref(),
            Some("kani-token-1")
        );
        assert!(handler.emit_activation_token(999).is_none());
        assert_eq!(
            handler.drain_events(),
            vec![NotificationEvent::ActivationToken {
                id,
                token: "kani-token-1".into()
            }]
        );
        assert!(handler.get(id).is_some());
    }

    #[test]
    fn reload_keep_on_reload_semantics() {
        let mut handler = NotificationHandler::new(true);
        let id = handler.notify(request("kept"), 0);
        handler.reload(true);
        assert!(handler.get(id).is_some());
        assert!(handler.drain_events().is_empty());

        handler.reload(false);
        assert!(handler.is_empty());
        assert_eq!(
            handler.drain_events(),
            vec![NotificationEvent::Closed {
                id,
                reason: CloseReason::Expired
            }]
        );
        assert!(!handler.keep_on_reload());

        let caps = vec!["body".to_string(), "actions".to_string()];
        handler.reload_with_capabilities(&caps, true);
        assert_eq!(handler.capabilities(), caps);
    }

    #[test]
    fn action_and_hint_conversion() {
        let actions = vec![
            "default".to_string(),
            "Open".to_string(),
            "reply".to_string(),
            "Reply".to_string(),
            "dangling".to_string(),
        ];
        assert_eq!(
            actions_from_flat(actions),
            vec![
                ("default".to_string(), "Open".to_string()),
                ("reply".to_string(), "Reply".to_string())
            ]
        );
        let mut hints = HashMap::new();
        hints.insert("urgency".into(), OwnedValue::from(2_u8));
        let request = notify_request_from_flat(
            "app".into(),
            0,
            "icon".into(),
            "sum".into(),
            "body".into(),
            vec!["default".into(), "Open".into()],
            &hints,
            -1,
        );
        assert_eq!(request.actions, vec![("default".into(), "Open".into())]);
        assert_eq!(
            request.hints.get("urgency").and_then(VariantValue::as_i64),
            Some(2)
        );
        assert_eq!(request.expire_timeout, -1);
    }
    #[test]
    fn inline_reply_hints_and_close_reasons_are_preserved() {
        let mut handler = NotificationHandler::new(false);
        let mut req = request("replyable");
        req.actions = vec![("inline-reply".into(), "Reply".into())];
        req.hints.insert("desktop-entry".into(), VariantValue::String("mail".into()));
        req.hints.insert("image-path".into(), VariantValue::String("file:///icon.png".into()));
        req.hints.insert("category".into(), VariantValue::String("email".into()));
        req.hints.insert(
            "inline-reply-placeholder".into(),
            VariantValue::String("Type a reply".into()),
        );
        req.expire_timeout = 50;
        let id = handler.notify(req, 1000);
        let record = handler.get(id).unwrap();
        assert_eq!(record.desktop_entry, "mail");
        assert_eq!(record.image, "file:///icon.png");
        assert_eq!(record.category, "email");
        assert_eq!(record.inline_reply_placeholder, "Type a reply");
        assert!(record.has_inline_reply);
        assert_eq!(record.inline_reply_action(), Some("inline-reply"));
        assert_eq!(record.default_action(), None);
        assert_eq!(record.urgency, kani_shell::services::notifications::Urgency::Normal);

        assert!(handler.invoke_reply(id, "hello back"));
        assert_eq!(
            handler.get(id).unwrap().hint_str("inline-reply-text"),
            Some("hello back")
        );
        let events = handler.drain_events();
        assert_eq!(
            events,
            vec![NotificationEvent::ActionInvoked {
                id,
                action: "inline-reply".into()
            }]
        );
        assert_eq!(handler.expire(1049), Vec::<u32>::new());
        assert_eq!(handler.expire(1050), vec![id]);
        assert_eq!(
            handler.drain_events(),
            vec![NotificationEvent::Closed {
                id,
                reason: CloseReason::Expired
            }]
        );
        assert_eq!(CloseReason::ClosedByCall.as_u32(), 3);
        assert_eq!(CloseReason::Undefined.as_u32(), 4);
        assert!(!handler.invoke_reply(999, "missing"));
    }

}
