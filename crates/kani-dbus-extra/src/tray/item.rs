// SPDX-License-Identifier: AGPL-3.0-only
//! Pure StatusNotifierItem property parsing.

use kani_shell::services::{StatusNotifierItem, TrayCategory, TrayStatus};

use crate::value::{PropMap, PropValue, get_bool, get_str, get_structure};

/// A resolved StatusNotifierItem address on the bus.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ItemAddress {
    pub bus_name: String,
    pub object_path: String,
}

impl ItemAddress {
    pub fn new(bus_name: impl Into<String>, object_path: impl Into<String>) -> Self {
        Self { bus_name: bus_name.into(), object_path: object_path.into() }
    }

    /// Stable identity for maps keyed by bus name + object path.
    pub fn key(&self) -> String {
        format!("{}{}", self.bus_name, self.object_path)
    }
}

/// Parses a watcher entry (`busName/path` or just `busName`).
///
/// The StatusNotifierWatcher spec allows both `:1.42/StatusNotifierItem` and
/// `:1.42` (default path). Paths starting with `/` without a bus name cannot
/// be resolved without the signal sender and return `None`.
pub fn parse_registered_item(entry: &str) -> Option<ItemAddress> {
    let entry = entry.trim();
    if entry.is_empty() || entry.starts_with('/') {
        return None;
    }
    if let Some((bus_name, rest)) = entry.split_once('/') {
        if bus_name.is_empty() {
            return None;
        }
        Some(ItemAddress::new(bus_name, format!("/{rest}")))
    } else {
        Some(ItemAddress::new(entry, "/StatusNotifierItem"))
    }
}

/// Parses the `ToolTip` property `(s a(iiay) s s)` into title/description.
pub fn parse_tooltip(props: &PropMap) -> (String, String) {
    let Some(fields) = get_structure(props, "ToolTip") else {
        return (String::new(), String::new());
    };
    let title = fields.get(2).and_then(PropValue::as_str).unwrap_or_default().to_string();
    let description = fields.get(3).and_then(PropValue::as_str).unwrap_or_default().to_string();
    (title, description)
}

/// Maps `GetAll(org.kde.StatusNotifierItem)` properties to the kani-shell
/// tray item model.
pub fn parse_item_properties(
    bus_name: &str,
    object_path: &str,
    props: &PropMap,
) -> StatusNotifierItem {
    let id = get_str(props, "Id").unwrap_or_default().to_string();
    let id = if id.is_empty() { format!("{bus_name}{object_path}") } else { id };
    let title = get_str(props, "Title").unwrap_or_default().to_string();
    let (tooltip_title, tooltip_description) = parse_tooltip(props);
    let menu_path = get_str(props, "Menu")
        .map(str::trim)
        .filter(|path| !path.is_empty() && *path != "/")
        .map(str::to_string);
    StatusNotifierItem {
        id,
        bus_name: bus_name.to_string(),
        object_path: object_path.to_string(),
        title,
        status: TrayStatus::parse(get_str(props, "Status").unwrap_or("Active")),
        category: TrayCategory::parse(get_str(props, "Category").unwrap_or("ApplicationStatus")),
        icon_name: get_str(props, "IconName").unwrap_or_default().to_string(),
        attention_icon_name: get_str(props, "AttentionIconName").unwrap_or_default().to_string(),
        overlay_icon_name: get_str(props, "OverlayIconName").unwrap_or_default().to_string(),
        tooltip_title,
        tooltip_description,
        menu_path,
        item_is_menu: get_bool(props, "ItemIsMenu").unwrap_or(false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::value::PropValue;

    fn tooltip(icon: &str, title: &str, description: &str) -> PropValue {
        PropValue::Structure(vec![
            PropValue::String(icon.into()),
            PropValue::List(vec![]),
            PropValue::String(title.into()),
            PropValue::String(description.into()),
        ])
    }

    fn item_map() -> PropMap {
        let mut map = PropMap::new();
        map.insert("Id".into(), PropValue::String("kdeconnect".into()));
        map.insert("Title".into(), PropValue::String("KDE Connect".into()));
        map.insert("Status".into(), PropValue::String("NeedsAttention".into()));
        map.insert("Category".into(), PropValue::String("Communications".into()));
        map.insert("IconName".into(), PropValue::String("kdeconnect".into()));
        map.insert("AttentionIconName".into(), PropValue::String("kdeconnect-attention".into()));
        map.insert("OverlayIconName".into(), PropValue::String("overlay".into()));
        map.insert("ToolTip".into(), tooltip("kdeconnect", "KDE Connect", "Connected"));
        map.insert("Menu".into(), PropValue::String("/MenuBar".into()));
        map.insert("ItemIsMenu".into(), PropValue::Bool(true));
        map
    }

    #[test]
    fn parses_watcher_entries() {
        assert_eq!(
            parse_registered_item(":1.42/StatusNotifierItem"),
            Some(ItemAddress::new(":1.42", "/StatusNotifierItem"))
        );
        assert_eq!(
            parse_registered_item(":1.42"),
            Some(ItemAddress::new(":1.42", "/StatusNotifierItem"))
        );
        assert_eq!(
            parse_registered_item("org.kde.StatusNotifierItem-123-1/org/ayatana/NotificationItem/foo"),
            Some(ItemAddress::new(
                "org.kde.StatusNotifierItem-123-1",
                "/org/ayatana/NotificationItem/foo"
            ))
        );
        assert_eq!(parse_registered_item(""), None);
        assert_eq!(parse_registered_item("/only/path"), None);
    }

    #[test]
    fn maps_full_item_properties() {
        let item = parse_item_properties(":1.77", "/StatusNotifierItem", &item_map());
        assert_eq!(item.id, "kdeconnect");
        assert_eq!(item.bus_name, ":1.77");
        assert_eq!(item.object_path, "/StatusNotifierItem");
        assert_eq!(item.title, "KDE Connect");
        assert_eq!(item.status, TrayStatus::NeedsAttention);
        assert_eq!(item.category, TrayCategory::Communications);
        assert_eq!(item.icon_name, "kdeconnect");
        assert_eq!(item.attention_icon_name, "kdeconnect-attention");
        assert_eq!(item.overlay_icon_name, "overlay");
        assert_eq!(item.effective_icon(), "kdeconnect-attention");
        assert_eq!(item.tooltip_title, "KDE Connect");
        assert_eq!(item.tooltip_description, "Connected");
        assert_eq!(item.menu_path.as_deref(), Some("/MenuBar"));
        assert!(item.item_is_menu);
    }

    #[test]
    fn defaults_and_empty_menu_path() {
        let mut props = PropMap::new();
        props.insert("Menu".into(), PropValue::String("/".into()));
        props.insert("Status".into(), PropValue::String("Bogus".into()));
        let item = parse_item_properties(":1.5", "/Item", &props);
        assert_eq!(item.id, ":1.5/Item");
        assert_eq!(item.status, TrayStatus::Active);
        assert_eq!(item.category, TrayCategory::ApplicationStatus);
        assert_eq!(item.menu_path, None);
        assert_eq!(item.tooltip_title, "");
        assert_eq!(item.effective_icon(), "");
        // Missing Menu yields None too.
        let props = PropMap::new();
        assert_eq!(parse_item_properties(":1.6", "/x", &props).menu_path, None);
    }
}
