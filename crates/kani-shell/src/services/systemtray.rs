//! StatusNotifierItem (system tray) pure model.

use std::collections::BTreeMap;

pub const WATCHER_SERVICE: &str = "org.kde.StatusNotifierWatcher";
pub const WATCHER_PATH: &str = "/StatusNotifierWatcher";
pub const ITEM_INTERFACE: &str = "org.kde.StatusNotifierItem";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TrayStatus {
    Passive,
    #[default]
    Active,
    NeedsAttention,
}

impl TrayStatus {
    pub fn parse(value: &str) -> Self {
        match value {
            "Passive" => TrayStatus::Passive,
            "NeedsAttention" => TrayStatus::NeedsAttention,
            _ => TrayStatus::Active,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            TrayStatus::Passive => "Passive",
            TrayStatus::Active => "Active",
            TrayStatus::NeedsAttention => "NeedsAttention",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TrayCategory {
    #[default]
    ApplicationStatus,
    Communications,
    SystemServices,
    Hardware,
}

impl TrayCategory {
    pub fn parse(value: &str) -> Self {
        match value {
            "Communications" => TrayCategory::Communications,
            "SystemServices" => TrayCategory::SystemServices,
            "Hardware" => TrayCategory::Hardware,
            _ => TrayCategory::ApplicationStatus,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct StatusNotifierItem {
    pub id: String,
    pub bus_name: String,
    pub object_path: String,
    pub title: String,
    pub status: TrayStatus,
    pub category: TrayCategory,
    pub icon_name: String,
    pub attention_icon_name: String,
    pub overlay_icon_name: String,
    pub tooltip_title: String,
    pub tooltip_description: String,
    pub menu_path: Option<String>,
    pub item_is_menu: bool,
}

impl Default for StatusNotifierItem {
    fn default() -> Self {
        Self {
            id: String::new(),
            bus_name: String::new(),
            object_path: String::from("/StatusNotifierItem"),
            title: String::new(),
            status: TrayStatus::Active,
            category: TrayCategory::ApplicationStatus,
            icon_name: String::new(),
            attention_icon_name: String::new(),
            overlay_icon_name: String::new(),
            tooltip_title: String::new(),
            tooltip_description: String::new(),
            menu_path: None,
            item_is_menu: false,
        }
    }
}

impl StatusNotifierItem {
    pub fn new(id: impl Into<String>, bus_name: impl Into<String>) -> Self {
        Self { id: id.into(), bus_name: bus_name.into(), ..Self::default() }
    }

    pub fn effective_icon(&self) -> &str {
        if self.status == TrayStatus::NeedsAttention && !self.attention_icon_name.is_empty() {
            &self.attention_icon_name
        } else {
            &self.icon_name
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayEvent {
    ItemAdded(String),
    ItemRemoved(String),
    Activated { id: String, secondary: bool, x: i32, y: i32 },
    StatusChanged { id: String, status: TrayStatus },
}

/// In-memory tray item registry.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SystemTrayModel {
    items: BTreeMap<String, StatusNotifierItem>,
    events: Vec<TrayEvent>,
}

impl SystemTrayModel {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn items(&self) -> impl Iterator<Item = &StatusNotifierItem> {
        self.items.values()
    }

    pub fn item(&self, id: &str) -> Option<&StatusNotifierItem> {
        self.items.get(id)
    }

    /// Adds an item; event `ItemAdded` fires only for a new id.
    pub fn add_item(&mut self, item: StatusNotifierItem) {
        let id = item.id.clone();
        if self.items.insert(id.clone(), item).is_none() {
            self.events.push(TrayEvent::ItemAdded(id));
        }
    }

    pub fn remove_item(&mut self, id: &str) -> Option<StatusNotifierItem> {
        let removed = self.items.remove(id)?;
        self.events.push(TrayEvent::ItemRemoved(id.to_string()));
        Some(removed)
    }

    pub fn set_status(&mut self, id: &str, status: TrayStatus) -> bool {
        let Some(item) = self.items.get_mut(id) else {
            return false;
        };
        if item.status == status {
            return false;
        }
        item.status = status;
        self.events.push(TrayEvent::StatusChanged { id: id.to_string(), status });
        true
    }

    pub fn activate(&mut self, id: &str, secondary: bool, x: i32, y: i32) -> bool {
        if !self.items.contains_key(id) {
            return false;
        }
        self.events.push(TrayEvent::Activated { id: id.to_string(), secondary, x, y });
        true
    }

    pub fn items_needing_attention(&self) -> impl Iterator<Item = &StatusNotifierItem> {
        self.items.values().filter(|i| i.status == TrayStatus::NeedsAttention)
    }

    pub fn drain_events(&mut self) -> Vec<TrayEvent> {
        std::mem::take(&mut self.events)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn add_update_activate_and_remove_item() {
        let mut tray = SystemTrayModel::new();
        let mut item = StatusNotifierItem::new("app", ":1.42");
        item.title = "App".into();
        item.icon_name = "app-icon".into();
        item.attention_icon_name = "app-attention".into();
        item.menu_path = Some("/MenuBar".into());
        tray.add_item(item);
        assert_eq!(tray.drain_events(), vec![TrayEvent::ItemAdded("app".into())]);

        assert_eq!(tray.item("app").unwrap().effective_icon(), "app-icon");
        assert!(tray.set_status("app", TrayStatus::NeedsAttention));
        assert!(!tray.set_status("app", TrayStatus::NeedsAttention));
        assert_eq!(tray.item("app").unwrap().effective_icon(), "app-attention");
        assert_eq!(tray.items_needing_attention().count(), 1);
        assert!(tray.activate("app", false, 10, 20));
        assert!(!tray.activate("missing", false, 0, 0));
        let events = tray.drain_events();
        assert_eq!(events[0], TrayEvent::StatusChanged { id: "app".into(), status: TrayStatus::NeedsAttention });
        assert_eq!(events[1], TrayEvent::Activated { id: "app".into(), secondary: false, x: 10, y: 20 });
        assert!(tray.remove_item("app").is_some());
        assert!(tray.items().next().is_none());
        assert_eq!(TrayStatus::parse("Passive"), TrayStatus::Passive);
        assert_eq!(TrayStatus::Active.as_str(), "Active");
        assert_eq!(TrayCategory::parse("Hardware"), TrayCategory::Hardware);
    }
}
