//! NetworkManager connection model.
//!
//! Pure connection/state tracking; activating or adding connections produces a
//! [`NetworkAction`] that a future NetworkManager D-Bus adapter executes.

use std::collections::BTreeMap;

pub const NM_SERVICE: &str = "org.freedesktop.NetworkManager";
pub const NM_PATH: &str = "/org/freedesktop/NetworkManager";
pub const NM_CONNECTION_INTERFACE: &str = "org.freedesktop.NetworkManager.Connection.Active";
pub const NM_SETTINGS_CONNECTION_INTERFACE: &str = "org.freedesktop.NetworkManager.Settings.Connection";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ConnectionState {
    #[default]
    Unknown,
    Activating,
    Activated,
    Deactivating,
    Deactivated,
}

impl ConnectionState {
    pub fn from_u32(value: u32) -> Self {
        match value {
            1 => ConnectionState::Activating,
            2 => ConnectionState::Activated,
            3 => ConnectionState::Deactivating,
            4 => ConnectionState::Deactivated,
            _ => ConnectionState::Unknown,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            ConnectionState::Unknown => "unknown",
            ConnectionState::Activating => "activating",
            ConnectionState::Activated => "activated",
            ConnectionState::Deactivating => "deactivating",
            ConnectionState::Deactivated => "deactivated",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct NetworkConnection {
    pub path: String,
    pub id: String,
    pub uuid: String,
    pub connection_type: String,
    pub state: ConnectionState,
    pub active: bool,
    pub ipv4: Option<String>,
}

impl NetworkConnection {
    pub fn new(path: impl Into<String>, id: impl Into<String>, connection_type: impl Into<String>) -> Self {
        Self {
            path: path.into(),
            id: id.into(),
            connection_type: connection_type.into(),
            ..Self::default()
        }
    }

    pub fn is_wifi(&self) -> bool {
        self.connection_type == "802-11-wireless"
    }

    pub fn is_ethernet(&self) -> bool {
        self.connection_type == "802-3-ethernet"
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetworkEvent {
    ConnectionAdded(String),
    ConnectionRemoved(String),
    Activated(String),
    Deactivated(String),
    StateChanged { path: String, state: ConnectionState },
}

/// Action a NetworkManager backend should perform.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NetworkAction {
    Activate { connection_path: String, connection_uuid: String },
    Deactivate { active_path: String },
    AddWifi { ssid: String, psk: Option<String> },
    Remove { connection_path: String },
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct NetworkManagerModel {
    connections: BTreeMap<String, NetworkConnection>,
    active_path: Option<String>,
    events: Vec<NetworkEvent>,
    pending_actions: Vec<NetworkAction>,
}

impl NetworkManagerModel {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn connections(&self) -> impl Iterator<Item = &NetworkConnection> {
        self.connections.values()
    }

    pub fn connection(&self, path: &str) -> Option<&NetworkConnection> {
        self.connections.get(path)
    }

    pub fn active_connection(&self) -> Option<&NetworkConnection> {
        self.active_path.as_deref().and_then(|p| self.connections.get(p))
    }

    pub fn update_connection(&mut self, connection: NetworkConnection) {
        let path = connection.path.clone();
        let was_active = self.connections.get(&path).is_some_and(|c| c.active);
        let was_state = self.connections.get(&path).map(|c| c.state);
        let now_active = connection.active;
        let now_state = connection.state;
        if self.connections.insert(path.clone(), connection).is_none() {
            self.events.push(NetworkEvent::ConnectionAdded(path.clone()));
        }
        if was_state.is_some_and(|s| s != now_state) {
            self.events.push(NetworkEvent::StateChanged { path: path.clone(), state: now_state });
        }
        if !was_active && now_active {
            if let Some(old) = self.active_path.take()
                && let Some(previous) = self.connections.get_mut(&old)
            {
                previous.active = false;
            }
            self.active_path = Some(path.clone());
            self.events.push(NetworkEvent::Activated(path));
        } else if was_active && !now_active {
            if self.active_path.as_deref() == Some(path.as_str()) {
                self.active_path = None;
            }
            self.events.push(NetworkEvent::Deactivated(path));
        }
    }

    pub fn remove_connection(&mut self, path: &str) -> Option<NetworkConnection> {
        let removed = self.connections.remove(path)?;
        if self.active_path.as_deref() == Some(path) {
            self.active_path = None;
            self.events.push(NetworkEvent::Deactivated(path.to_string()));
        }
        self.events.push(NetworkEvent::ConnectionRemoved(path.to_string()));
        Some(removed)
    }

    /// Queues an activation action for an existing connection.
    pub fn request_activate(&mut self, path: &str) -> Option<&NetworkAction> {
        let connection = self.connections.get(path)?;
        self.pending_actions.push(NetworkAction::Activate {
            connection_path: connection.path.clone(),
            connection_uuid: connection.uuid.clone(),
        });
        self.pending_actions.last()
    }

    pub fn request_deactivate(&mut self) -> Option<&NetworkAction> {
        let active = self.active_connection()?;
        self.pending_actions.push(NetworkAction::Deactivate { active_path: active.path.clone() });
        self.pending_actions.last()
    }

    pub fn request_add_wifi(&mut self, ssid: impl Into<String>, psk: Option<String>) -> &NetworkAction {
        self.pending_actions.push(NetworkAction::AddWifi { ssid: ssid.into(), psk });
        self.pending_actions.last().unwrap()
    }

    pub fn request_remove(&mut self, path: &str) -> bool {
        if !self.connections.contains_key(path) {
            return false;
        }
        self.pending_actions.push(NetworkAction::Remove { connection_path: path.to_string() });
        true
    }

    pub fn drain_actions(&mut self) -> Vec<NetworkAction> {
        std::mem::take(&mut self.pending_actions)
    }

    pub fn drain_events(&mut self) -> Vec<NetworkEvent> {
        std::mem::take(&mut self.events)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wifi(path: &str, id: &str) -> NetworkConnection {
        let mut c = NetworkConnection::new(path, id, "802-11-wireless");
        c.uuid = format!("uuid-{id}");
        c
    }

    #[test]
    fn connections_activate_deactivate_and_events() {
        let mut model = NetworkManagerModel::new();
        let mut c1 = wifi("/1", "Home");
        c1.state = ConnectionState::Activated;
        c1.active = true;
        c1.ipv4 = Some("192.168.1.10".into());
        model.update_connection(c1);
        assert_eq!(model.active_connection().unwrap().id, "Home");
        assert!(model.connection("/1").unwrap().is_wifi());

        let mut c2 = wifi("/2", "Cafe");
        c2.state = ConnectionState::Activating;
        model.update_connection(c2);
        assert_eq!(model.active_connection().unwrap().id, "Home");

        let mut c2_active = wifi("/2", "Cafe");
        c2_active.state = ConnectionState::Activated;
        c2_active.active = true;
        model.update_connection(c2_active);
        assert_eq!(model.active_connection().unwrap().id, "Cafe");
        assert!(!model.connection("/1").unwrap().active);
        assert!(model.connection("/1").unwrap().is_wifi());
        assert!(NetworkConnection::new("/3", "eth", "802-3-ethernet").is_ethernet());

        model.remove_connection("/2");
        assert!(model.active_connection().is_none());
        let events = model.drain_events();
        assert!(events.iter().any(|e| matches!(e, NetworkEvent::Activated(p) if p == "/1")));
        assert!(events.iter().any(|e| matches!(e, NetworkEvent::Deactivated(p) if p == "/2")));
        assert!(events.iter().any(|e| matches!(e, NetworkEvent::ConnectionRemoved(p) if p == "/2")));
    }

    #[test]
    fn actions_are_queued_for_backend() {
        let mut model = NetworkManagerModel::new();
        model.update_connection(wifi("/1", "Home"));
        assert!(model.request_activate("/1").is_some());
        assert!(model.request_activate("/missing").is_none());
        assert!(model.request_deactivate().is_none());
        model.request_add_wifi("NewNet", Some("secret".into()));
        assert!(model.request_remove("/1"));
        assert!(!model.request_remove("/missing"));
        let actions = model.drain_actions();
        assert_eq!(actions.len(), 3);
        assert_eq!(
            actions[0],
            NetworkAction::Activate { connection_path: "/1".into(), connection_uuid: "uuid-Home".into() }
        );
        assert_eq!(actions[1], NetworkAction::AddWifi { ssid: "NewNet".into(), psk: Some("secret".into()) });
        assert_eq!(actions[2], NetworkAction::Remove { connection_path: "/1".into() });
        assert_eq!(ConnectionState::from_u32(2), ConnectionState::Activated);
        assert_eq!(ConnectionState::Deactivated.as_str(), "deactivated");
    }
}
