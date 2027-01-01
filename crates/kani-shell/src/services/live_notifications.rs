//! Live `org.freedesktop.Notifications` daemon for the runtime layer.
//!
//! Runs a blocking zbus connection on a dedicated thread, reuses the pure
//! [`NotificationServer`] state machine for ids/expiry/actions/close reasons,
//! emits the standard signals directly and forwards incoming notifications to
//! the runtime through [`ServiceEvent::Notifications`].

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{SystemTime, UNIX_EPOCH};

use zbus::zvariant::OwnedValue;

use crate::services::live::{NotificationEventInfo, NotificationsSnapshot, ServiceEvent};
use crate::services::mpris::VariantValue;
use crate::services::notifications::{
    CloseReason, NotificationServer, NotificationTransport, NotifyRequest, NOTIFICATIONS_INTERFACE,
    NOTIFICATIONS_NAME, NOTIFICATIONS_PATH,
};

#[derive(Clone)]
struct BusTransport {
    connection: zbus::blocking::Connection,
}

impl NotificationTransport for BusTransport {
    fn emit_closed(&mut self, id: u32, reason: CloseReason) {
        let _ = self.connection.emit_signal(
            None::<&str>,
            NOTIFICATIONS_PATH,
            NOTIFICATIONS_INTERFACE,
            "NotificationClosed",
            &(id, reason.as_u32()),
        );
    }

    fn emit_action_invoked(&mut self, id: u32, action: &str) {
        let _ = self.connection.emit_signal(
            None::<&str>,
            NOTIFICATIONS_PATH,
            NOTIFICATIONS_INTERFACE,
            "ActionInvoked",
            &(id, action),
        );
    }

    fn activation_token(&self, id: u32) -> Option<String> {
        Some(format!("kani-token-{id}"))
    }
}

struct NotificationsIface {
    server: Arc<Mutex<NotificationServer<BusTransport>>>,
    events: Sender<ServiceEvent>,
}

fn hints_to_variants(
    hints: &HashMap<String, OwnedValue>,
) -> BTreeMap<String, VariantValue> {
    hints
        .iter()
        .map(|(key, value)| {
            (
                key.clone(),
                crate::services::live::from_zvalue(value).to_variant(),
            )
        })
        .collect()
}

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl NotificationsIface {
    #[allow(clippy::too_many_arguments)]
    fn notify(
        &self,
        app_name: String,
        replaces_id: u32,
        app_icon: String,
        summary: String,
        body: String,
        actions: Vec<String>,
        hints: HashMap<String, OwnedValue>,
        expire_timeout: i32,
    ) -> zbus::fdo::Result<u32> {
        let actions: Vec<(String, String)> = actions
            .chunks_exact(2)
            .map(|pair| (pair[0].clone(), pair[1].clone()))
            .collect();
        let hint_map = hints_to_variants(&hints);
        let request = NotifyRequest {
            app_name: app_name.clone(),
            replaces_id,
            app_icon: app_icon.clone(),
            summary: summary.clone(),
            body: body.clone(),
            actions: actions.clone(),
            hints: hint_map.clone(),
            expire_timeout,
        };
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        let id = {
            let mut server = self.server.lock().unwrap_or_else(|e| e.into_inner());
            server.notify(request, now)
        };
        let _ = self.events.send(ServiceEvent::Notifications(
            NotificationsSnapshot {
                events: vec![NotificationEventInfo::Notify {
                    id,
                    app_name,
                    app_icon,
                    summary,
                    body,
                    actions,
                    hints: hint_map,
                    expire_timeout,
                }],
            },
        ));
        Ok(id)
    }

    fn close_notification(&self, id: u32) -> zbus::fdo::Result<()> {
        let closed = {
            let mut server = self.server.lock().unwrap_or_else(|e| e.into_inner());
            server.close_by_client(id)
        };
        if closed {
            let _ = self.events.send(ServiceEvent::Notifications(
                NotificationsSnapshot {
                    events: vec![NotificationEventInfo::Closed {
                        id,
                        reason: CloseReason::ClosedByCall.as_u32(),
                    }],
                },
            ));
        }
        Ok(())
    }

    fn get_capabilities(&self) -> zbus::fdo::Result<Vec<String>> {
        let server = self.server.lock().unwrap_or_else(|e| e.into_inner());
        Ok(server.capabilities().to_vec())
    }

    fn get_server_information(&self) -> zbus::fdo::Result<(String, String, String, String)> {
        let server = self.server.lock().unwrap_or_else(|e| e.into_inner());
        let (name, vendor, version, spec) = server.server_information();
        Ok((
            name.to_string(),
            vendor.to_string(),
            version.to_string(),
            spec.to_string(),
        ))
    }
}

/// Handle to a live notification daemon owned by the runtime.
pub struct LiveNotificationServer {
    connection: zbus::blocking::Connection,
    server: Arc<Mutex<NotificationServer<BusTransport>>>,
    stop: Arc<AtomicBool>,
    wake: Arc<(Mutex<bool>, std::sync::Condvar)>,
    join: Option<JoinHandle<()>>,
}

impl LiveNotificationServer {
    pub fn connection(&self) -> &zbus::blocking::Connection {
        &self.connection
    }

    pub fn emit_closed(&self, id: u32, reason: CloseReason) -> bool {
        let mut server = self.server.lock().unwrap_or_else(|e| e.into_inner());
        server.close(id, reason)
    }

    pub fn emit_action_invoked(&self, id: u32, action: &str) {
        let _ = self.connection.emit_signal(
            None::<&str>,
            NOTIFICATIONS_PATH,
            NOTIFICATIONS_INTERFACE,
            "ActionInvoked",
            &(id, action),
        );
    }

    pub fn emit_activation_token(&self, id: u32, token: &str) {
        let _ = self.connection.emit_signal(
            None::<&str>,
            NOTIFICATIONS_PATH,
            NOTIFICATIONS_INTERFACE,
            "ActivationToken",
            &(id, token),
        );
    }

    /// Dispatches an inline reply for a live notification. Marks the stored
    /// notification with the reply payload and emits the conventional
    /// `NotificationReplied` signal plus an `ActionInvoked` signal for the
    /// inline-reply action key.
    pub fn emit_reply(&self, id: u32, reply: &str) -> bool {
        let invoked = {
            let mut server = self.server.lock().unwrap_or_else(|e| e.into_inner());
            server.invoke_reply(id, reply)
        };
        if invoked {
            // `invoke_reply` emits `ActionInvoked` through the shared server
            // transport; emit the inline reply payload signal as well.
            let _ = self.connection.emit_signal(
                None::<&str>,
                NOTIFICATIONS_PATH,
                NOTIFICATIONS_INTERFACE,
                "NotificationReplied",
                &(id, reply),
            );
        }
        invoked
    }

    pub fn is_running(&self) -> bool {
        self.join.as_ref().is_some_and(|join| !join.is_finished())
    }

    fn stop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        {
            let (lock, cvar) = &*self.wake;
            let mut stopped = lock.lock().unwrap_or_else(|e| e.into_inner());
            *stopped = true;
            cvar.notify_all();
        }
        let _ = self
            .connection
            .release_name(NOTIFICATIONS_NAME);
        let _ = self
            .connection
            .object_server()
            .remove::<NotificationsIface, _>(NOTIFICATIONS_PATH);
        let conn = self.connection.clone();
        let _ = conn.close();
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

impl Drop for LiveNotificationServer {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Spawns a live notification daemon on the given D-Bus address. Returns an
/// error synchronously when the address is invalid or the connection cannot
/// be established. Name conflicts are reported through `events` and stop the
/// worker without stealing the existing daemon's name.
pub fn spawn_live_notification_server(
    address: String,
    events: Sender<ServiceEvent>,
) -> Result<LiveNotificationServer, String> {
    let connection = match address.as_str() {
        "session" => zbus::blocking::Connection::session()
            .map_err(|err| format!("failed to connect session bus: {err}"))?,
        "system" => zbus::blocking::Connection::system()
            .map_err(|err| format!("failed to connect system bus: {err}"))?,
        _ => {
            let builder = zbus::blocking::connection::Builder::address(address.as_str())
                .map_err(|err| format!("invalid bus address '{address}': {err}"))?;
            builder
                .build()
                .map_err(|err| format!("failed to connect notification daemon: {err}"))?
        }
    };
    let transport = BusTransport {
        connection: connection.clone(),
    };
    let server = Arc::new(Mutex::new(NotificationServer::new(transport)));
    let iface = NotificationsIface {
        server: server.clone(),
        events: events.clone(),
    };
    connection
        .object_server()
        .at(NOTIFICATIONS_PATH, iface)
        .map_err(|err| format!("failed to register notifications object: {err}"))?;
    let flags = zbus::fdo::RequestNameFlags::DoNotQueue.into();
    match connection.request_name_with_flags(NOTIFICATIONS_NAME, flags) {
        Ok(zbus::fdo::RequestNameReply::PrimaryOwner)
        | Ok(zbus::fdo::RequestNameReply::AlreadyOwner) => {}
        Ok(other) => {
            let _ = connection
                .object_server()
                .remove::<NotificationsIface, _>(NOTIFICATIONS_PATH);
            let _ = events.send(ServiceEvent::Error {
                service: "notifications".into(),
                message: format!("{NOTIFICATIONS_NAME} already owned ({other})"),
            });
            return Err(format!("{NOTIFICATIONS_NAME} already owned ({other})"));
        }
        Err(err) => {
            let _ = connection
                .object_server()
                .remove::<NotificationsIface, _>(NOTIFICATIONS_PATH);
            return Err(format!("failed to own {NOTIFICATIONS_NAME}: {err}"));
        }
    }
    let stop = Arc::new(AtomicBool::new(false));
    let stop_flag = stop.clone();
    let wake = Arc::new((std::sync::Mutex::new(false), std::sync::Condvar::new()));
    let wake_thread = wake.clone();
    let join = thread::Builder::new()
        .name("kani-notifications-daemon".into())
        .spawn(move || {
            // The blocking connection's internal executor already serves
            // incoming method calls; this thread only needs to stay alive
            // until shutdown. Block on a condvar instead of polling every
            // 25ms so an idle daemon costs no wakeups.
            let (lock, cvar) = &*wake_thread;
            let mut stopped = lock.lock().unwrap_or_else(|e| e.into_inner());
            while !stop_flag.load(Ordering::Relaxed) && !*stopped {
                stopped = cvar
                    .wait(stopped)
                    .unwrap_or_else(|e| e.into_inner());
            }
        })
        .map_err(|err| format!("failed to spawn notification daemon thread: {err}"))?;
    Ok(LiveNotificationServer {
        connection,
        server,
        stop,
        wake,
        join: Some(join),
    })
}
