//! `org.freedesktop.portal.GlobalShortcuts` client (fallback transport).
//!
//! The primary live transport for QML `GlobalShortcut` objects is the
//! Hyprland global-shortcuts Wayland protocol
//! (`hyprland_global_shortcuts_manager_v1`, which KWin 6.x also exposes and
//! which reference Quickshell uses). When a compositor offers neither that
//! global nor a usable portal, registrations stay model-only and the host
//! records them as explicit fallbacks — nothing is faked. This module
//! implements the portal fallback for compositors/portals that do expose
//! `org.freedesktop.portal.GlobalShortcuts` (xdg-desktop-portal + backend):
//! session creation, shortcut binding, and `Activated`/`Deactivated`
//! mapping onto the same pressed/released model the Wayland path uses.
//!
//! The pure encode/decode helpers are unit-tested without a bus; the async
//! client needs an explicit [`zbus::Connection`] (never connects implicitly).

use std::collections::HashMap;

use zbus::zvariant::{ObjectPath, OwnedValue, Str, Value};

/// Portal interface / well-known name.
pub const PORTAL_INTERFACE: &str = "org.freedesktop.portal.GlobalShortcuts";
pub const PORTAL_NAME: &str = "org.freedesktop.portal.Desktop";
pub const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";

/// One shortcut to bind: `(id, options)` where options carry
/// `description` and optionally `preferred_trigger`.
#[derive(Debug, Clone, PartialEq)]
pub struct PortalShortcut {
    pub id: String,
    pub description: String,
    pub preferred_trigger: Option<String>,
}

/// Decoded `Activated`/`Deactivated` portal signal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortalActivation {
    pub session_handle: String,
    pub shortcut_id: String,
    pub timestamp_ms: u64,
    pub pressed: bool,
}

/// Build the `a(sa{sv})` argument for `BindShortcuts`.
pub fn encode_bind_shortcuts(
    shortcuts: &[PortalShortcut],
) -> Vec<(String, HashMap<String, OwnedValue>)> {
    shortcuts
        .iter()
        .map(|s| {
            let mut opts: HashMap<String, OwnedValue> = HashMap::new();
            opts.insert(
                "description".to_string(),
                OwnedValue::from(Str::from(s.description.as_str())),
            );
            if let Some(trigger) = &s.preferred_trigger {
                if !trigger.is_empty() {
                    opts.insert(
                        "preferred_trigger".to_string(),
                        OwnedValue::from(Str::from(trigger.as_str())),
                    );
                }
            }
            (s.id.clone(), opts)
        })
        .collect()
}

/// Build the setup `a{sv}` for `CreateSession` with stable handle tokens.
pub fn encode_create_session_options(
    handle_token: &str,
    session_token: &str,
) -> HashMap<String, OwnedValue> {
    let mut opts: HashMap<String, OwnedValue> = HashMap::new();
    opts.insert(
        "handle_token".to_string(),
        OwnedValue::from(Str::from(handle_token)),
    );
    opts.insert(
        "session_handle_token".to_string(),
        OwnedValue::from(Str::from(session_token)),
    );
    opts
}

/// Decode a portal `Activated`/`Deactivated` signal body
/// `(session_handle:o, shortcut_id:s, timestamp:t, options:a{sv})`.
pub fn decode_activation(
    body: &(ObjectPath<'_>, String, u64, HashMap<String, OwnedValue>),
    pressed: bool,
) -> PortalActivation {
    PortalActivation {
        session_handle: body.0.as_str().to_string(),
        shortcut_id: body.1.clone(),
        timestamp_ms: body.2,
        pressed,
    }
}

/// zbus proxy for `org.freedesktop.portal.GlobalShortcuts`.
#[zbus::proxy(
    interface = "org.freedesktop.portal.GlobalShortcuts",
    default_service = "org.freedesktop.portal.Desktop",
    default_path = "/org/freedesktop/portal/desktop"
)]
pub trait GlobalShortcuts {
    /// Create a session; returns the request handle path. The session handle
    /// arrives via the `Request::Response` signal (`session_handle` key).
    fn create_session(
        &self,
        options: &HashMap<String, OwnedValue>,
    ) -> zbus::Result<zbus::zvariant::OwnedObjectPath>;

    /// Bind shortcuts to a session; returns the request handle path.
    fn bind_shortcuts(
        &self,
        session_handle: &ObjectPath<'_>,
        shortcuts: &[(String, HashMap<String, OwnedValue>)],
        parent_window: &str,
        options: &HashMap<String, OwnedValue>,
    ) -> zbus::Result<zbus::zvariant::OwnedObjectPath>;

    /// List bound shortcuts for a session; returns the request handle path.
    fn list_shortcuts(
        &self,
        session_handle: &ObjectPath<'_>,
        options: &HashMap<String, OwnedValue>,
    ) -> zbus::Result<zbus::zvariant::OwnedObjectPath>;

    #[zbus(signal)]
    fn activated(
        &self,
        session_handle: ObjectPath<'_>,
        shortcut_id: String,
        timestamp: u64,
        options: HashMap<String, OwnedValue>,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    fn deactivated(
        &self,
        session_handle: ObjectPath<'_>,
        shortcut_id: String,
        timestamp: u64,
        options: HashMap<String, OwnedValue>,
    ) -> zbus::Result<()>;
}

/// High-level portal session driver. Owns the session handle once the
/// `Request::Response` for `CreateSession`/`BindShortcuts` arrives (the host
/// feeds decoded responses via [`Self::on_request_response`]).
#[derive(Debug, Clone, Default)]
pub struct PortalGlobalShortcuts {
    session_handle: Option<String>,
    pending_bind: Vec<PortalShortcut>,
    last_error: Option<String>,
}

impl PortalGlobalShortcuts {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn session_handle(&self) -> Option<&str> {
        self.session_handle.as_deref()
    }

    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    /// Queue shortcuts for the next `BindShortcuts` call (after session creation).
    pub fn queue_bind(&mut self, shortcut: PortalShortcut) {
        self.pending_bind.push(shortcut);
    }

    pub fn pending_bind(&self) -> &[PortalShortcut] {
        &self.pending_bind
    }

    /// Handle a `Request::Response` payload for our handles.
    /// `response` is the portal status code (0 = success); `results` may
    /// contain `session_handle` (string or object path) and `shortcuts`.
    pub fn on_request_response(
        &mut self,
        _handle: &str,
        response: u32,
        results: &HashMap<String, OwnedValue>,
    ) -> Result<(), String> {
        if response != 0 {
            let msg = format!("portal GlobalShortcuts request failed (status {response})");
            self.last_error = Some(msg.clone());
            return Err(msg);
        }
        if let Some(value) = results.get("session_handle") {
            match &**value {
                Value::ObjectPath(path) => {
                    self.session_handle = Some(path.as_str().to_string());
                }
                Value::Str(text) => {
                    self.session_handle = Some(text.as_str().to_string());
                }
                other => {
                    let _ = other;
                }
            }
        }
        Ok(())
    }

    /// Map a decoded portal activation onto `(shortcut_id, pressed, timestamp_ms)`.
    pub fn activation(&self, activation: &PortalActivation) -> (String, bool, u64) {
        (
            activation.shortcut_id.clone(),
            activation.pressed,
            activation.timestamp_ms,
        )
    }

    /// Whether this portal session is ready to bind (session handle known).
    pub fn is_ready(&self) -> bool {
        self.session_handle.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encode_bind_includes_description_and_trigger() {
        let encoded = encode_bind_shortcuts(&[
            PortalShortcut {
                id: "toggle".into(),
                description: "Toggle panel".into(),
                preferred_trigger: Some("SUPER+T".into()),
            },
            PortalShortcut {
                id: "close".into(),
                description: "Close".into(),
                preferred_trigger: None,
            },
        ]);
        assert_eq!(encoded.len(), 2);
        assert_eq!(encoded[0].0, "toggle");
        assert!(encoded[0].1.contains_key("description"));
        assert!(encoded[0].1.contains_key("preferred_trigger"));
        assert!(!encoded[1].1.contains_key("preferred_trigger"));
    }

    #[test]
    fn create_session_options_carry_tokens() {
        let opts = encode_create_session_options("kani_gs1", "kani_gs_session");
        assert!(opts.contains_key("handle_token"));
        assert!(opts.contains_key("session_handle_token"));
    }

    #[test]
    fn request_response_failure_is_recorded_not_faked() {
        let mut portal = PortalGlobalShortcuts::new();
        let empty: HashMap<String, OwnedValue> = HashMap::new();
        let result = portal.on_request_response("/org/freedesktop/portal/request/x/y", 2, &empty);
        assert!(result.is_err());
        assert!(portal.last_error().is_some());
        assert!(portal.session_handle().is_none());
        assert!(!portal.is_ready());
    }

    #[test]
    fn request_response_success_stores_session_handle() {
        let mut portal = PortalGlobalShortcuts::new();
        let mut results: HashMap<String, OwnedValue> = HashMap::new();
        results.insert(
            "session_handle".into(),
            OwnedValue::from(Str::from(
                "/org/freedesktop/portal/desktop/request/abc/session",
            )),
        );
        portal
            .on_request_response("/org/freedesktop/portal/request/abc/req", 0, &results)
            .unwrap();
        assert_eq!(
            portal.session_handle(),
            Some("/org/freedesktop/portal/desktop/request/abc/session")
        );
        assert!(portal.is_ready());
    }

    #[test]
    fn decode_activation_preserves_pressed_state() {
        let path = ObjectPath::try_from("/org/freedesktop/portal/desktop/request/a/s").unwrap();
        let body = (path, "toggle".to_string(), 42_000u64, HashMap::new());
        let on = decode_activation(&body, true);
        assert_eq!(on.shortcut_id, "toggle");
        assert!(on.pressed);
        assert_eq!(on.timestamp_ms, 42_000);
        let off = decode_activation(&body, false);
        assert!(!off.pressed);
    }
}
