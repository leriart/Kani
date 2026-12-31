// SPDX-License-Identifier: AGPL-3.0-only
//! DBusMenu layout parsing, diffing and D-Bus client.
//!
//! `com.canonical.dbusmenu` transports a recursive `(ia{sv}av)` layout. The
//! pure functions in this module convert it into kani-shell [`MenuItem`]s,
//! apply incremental item property updates and compute structural diffs.
//! [`DbusMenuClient`] implements the `kani-shell` [`DbusMenuBackend`] trait so
//! clicking a model item sends the real `Event` call.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use kani_shell::services::{
    DbusMenuBackend, DbusMenuModel, MenuEvent, MenuItem, MenuItemKind,
};
use zbus::zvariant::OwnedValue;

use crate::bus::{BusConnection, call_method};
use crate::error::{DbusExtraError, Result};
use crate::tray::proxy::{DBUSMENU_INTERFACE, DbusMenuProxyBlocking};
use crate::value::{PropMap, PropValue, from_owned, get, get_bool, get_i32, get_str, prop_map_from_hash_map};

/// Returns whether a watcher/DBusMenu interface name is handled by this module.
pub fn is_dbusmenu_interface(interface: &str) -> bool {
    interface == DBUSMENU_INTERFACE
}

/// Strips freedesktop menu mnemonics: `__` becomes `_` and single `_` is
/// removed. Used when mapping `label` into display text.
pub fn strip_mnemonic(label: &str) -> String {
    let mut out = String::with_capacity(label.len());
    let mut chars = label.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '_' {
            if chars.peek() == Some(&'_') {
                chars.next();
                out.push('_');
            }
        } else {
            out.push(ch);
        }
    }
    out
}

/// Parses a `GetLayout` reply `(revision, (id, properties, children))`.
pub fn parse_layout(revision: u32, layout: &PropValue) -> Result<(u32, MenuItem)> {
    let root = parse_menu_node(layout)?;
    Ok((revision, root))
}

/// Parses one recursive DBusMenu node.
pub fn parse_menu_node(node: &PropValue) -> Result<MenuItem> {
    let fields = node.as_structure().or_else(|| node.as_list()).ok_or_else(|| {
        DbusExtraError::InvalidProperty("DBusMenu node is not a structure".into())
    })?;
    if fields.len() < 3 {
        return Err(DbusExtraError::InvalidProperty(format!(
            "DBusMenu node has {} fields, expected (ia{{sv}}av)",
            fields.len()
        )));
    }
    let id = fields[0]
        .as_i32()
        .ok_or_else(|| DbusExtraError::InvalidProperty("DBusMenu node id is not an int".into()))?;
    let props = fields[1]
        .as_map()
        .ok_or_else(|| DbusExtraError::InvalidProperty("DBusMenu node properties are not a map".into()))?;
    let mut item = parse_menu_properties(id, props);
    let children = fields[2]
        .as_list()
        .or_else(|| if matches!(fields[2], PropValue::Structure(_)) { fields[2].as_list() } else { None })
        .ok_or_else(|| DbusExtraError::InvalidProperty("DBusMenu children are not an array".into()))?;
    for child in children {
        item.children.push(parse_menu_node(child)?);
    }
    Ok(item)
}

/// Converts a DBusMenu property map into a [`MenuItem`] (without children).
pub fn parse_menu_properties(id: i32, props: &PropMap) -> MenuItem {
    let label = get_str(props, "label").map(strip_mnemonic).unwrap_or_default();
    let enabled = get_bool(props, "enabled").unwrap_or(true);
    let visible = get_bool(props, "visible").unwrap_or(true);
    let is_separator = get_str(props, "type") == Some("separator");
    let has_toggle_type = get_str(props, "toggle-type").is_some_and(|t| !t.is_empty());
    let has_toggle_state = get(props, "toggle-state").is_some();
    let kind = if is_separator {
        MenuItemKind::Separator
    } else if has_toggle_type || has_toggle_state {
        MenuItemKind::Checkable
    } else {
        MenuItemKind::Standard
    };
    let toggle_state = get_i32(props, "toggle-state").unwrap_or(0).clamp(-1, 1) as i8;
    let icon_name = get_str(props, "icon-name")
        .filter(|name| !name.is_empty())
        .map(str::to_string);
    MenuItem {
        id,
        label,
        enabled,
        visible,
        kind,
        toggle_state,
        icon_name,
        children: Vec::new(),
    }
}

/// Applies `ItemsPropertiesUpdated` changes to one item. Returns whether any
/// field changed.
pub fn apply_item_properties(
    item: &mut MenuItem,
    changed: &PropMap,
    removed: &[String],
) -> bool {
    let mut before = item.clone();
    before.children.clear();
    for (key, value) in changed {
        match key.as_str() {
            "label" => {
                if let Some(label) = value.as_str() {
                    item.label = strip_mnemonic(label);
                }
            }
            "enabled" => {
                if let Some(enabled) = value.as_bool() {
                    item.enabled = enabled;
                }
            }
            "visible" => {
                if let Some(visible) = value.as_bool() {
                    item.visible = visible;
                }
            }
            "type" => {
                if let Some(kind) = value.as_str() {
                    if kind == "separator" {
                        item.kind = MenuItemKind::Separator;
                    } else if item.kind == MenuItemKind::Separator {
                        item.kind = if item.toggle_state != 0 {
                            MenuItemKind::Checkable
                        } else {
                            MenuItemKind::Standard
                        };
                    }
                }
            }
            "toggle-type" => {
                if let Some(toggle) = value.as_str() {
                    item.kind = if toggle.is_empty() {
                        MenuItemKind::Standard
                    } else {
                        MenuItemKind::Checkable
                    };
                }
            }
            "toggle-state" => {
                if let Some(state) = value.as_i32() {
                    item.toggle_state = state.clamp(-1, 1) as i8;
                    if item.kind != MenuItemKind::Separator {
                        item.kind = MenuItemKind::Checkable;
                    }
                }
            }
            "icon-name" => {
                item.icon_name = value
                    .as_str()
                    .filter(|name| !name.is_empty())
                    .map(str::to_string);
            }
            _ => {}
        }
    }
    for key in removed {
        match key.as_str() {
            "label" => item.label.clear(),
            "enabled" => item.enabled = true,
            "visible" => item.visible = true,
            "type" => {
                if item.kind == MenuItemKind::Separator {
                    item.kind = MenuItemKind::Standard;
                }
            }
            "toggle-type" => {
                if item.kind == MenuItemKind::Checkable {
                    item.kind = MenuItemKind::Standard;
                }
                item.toggle_state = 0;
            }
            "toggle-state" => item.toggle_state = 0,
            "icon-name" => item.icon_name = None,
            _ => {}
        }
    }
    let mut after = item.clone();
    after.children.clear();
    before != after
}

/// Applies a batch of `ItemsPropertiesUpdated` changes to a menu tree.
pub fn apply_properties_updated(
    root: &mut MenuItem,
    updated: &[(i32, PropMap)],
    removed: &[(i32, Vec<String>)],
) -> bool {
    let mut any = false;
    for (id, props) in updated {
        if let Some(item) = root.find_mut(*id) {
            any |= apply_item_properties(item, props, &[]);
        }
    }
    for (id, names) in removed {
        if let Some(item) = root.find_mut(*id) {
            any |= apply_item_properties(item, &PropMap::new(), names);
        }
    }
    any
}

/// One node-level difference between two menu layouts.
#[derive(Debug, Clone, PartialEq)]
pub enum MenuDiff {
    Added { parent: i32, item: MenuItem },
    Removed { parent: i32, id: i32 },
    Updated { id: i32, before: MenuItem, after: MenuItem },
}

fn shallow(item: &MenuItem) -> MenuItem {
    let mut clone = item.clone();
    clone.children.clear();
    clone
}

fn collect<'a>(
    item: &'a MenuItem,
    parent: i32,
    out: &mut BTreeMap<i32, (i32, &'a MenuItem)>,
) {
    out.insert(item.id, (parent, item));
    for child in &item.children {
        collect(child, item.id, out);
    }
}

/// Computes a deterministic node-level diff between two menu trees.
pub fn diff_menu(old: &MenuItem, new: &MenuItem) -> Vec<MenuDiff> {
    let mut old_nodes = BTreeMap::new();
    let mut new_nodes = BTreeMap::new();
    collect(old, -1, &mut old_nodes);
    collect(new, -1, &mut new_nodes);
    let mut diffs = Vec::new();
    for (id, (parent, _)) in &old_nodes {
        if !new_nodes.contains_key(id) {
            diffs.push(MenuDiff::Removed { parent: *parent, id: *id });
        }
    }
    for (id, (parent, item)) in &new_nodes {
        match old_nodes.get(id) {
            None => diffs.push(MenuDiff::Added { parent: *parent, item: shallow(item) }),
            Some((_, old_item)) => {
                let before = shallow(old_item);
                let after = shallow(item);
                if before != after {
                    diffs.push(MenuDiff::Updated { id: *id, before, after });
                }
            }
        }
    }
    diffs
}

/// Applies a [`MenuDiff`] to a tree without a full `GetLayout` (useful for
/// callers that already fetched a diff). Returns whether the tree changed.
pub fn apply_menu_diff(root: &mut MenuItem, diffs: &[MenuDiff]) -> bool {
    let mut changed = false;
    for diff in diffs {
        match diff {
            MenuDiff::Added { parent, item } => {
                if let Some(parent_item) = root.find_mut(*parent) {
                    parent_item.children.push(item.clone());
                    changed = true;
                }
            }
            MenuDiff::Removed { parent, id } => {
                if let Some(parent_item) = root.find_mut(*parent) {
                    let before = parent_item.children.len();
                    parent_item.children.retain(|child| child.id != *id);
                    changed |= parent_item.children.len() != before;
                }
            }
            MenuDiff::Updated { id, before: _, after } => {
                if let Some(item) = root.find_mut(*id) {
                    let children = std::mem::take(&mut item.children);
                    *item = after.clone();
                    item.children = children;
                    changed = true;
                }
            }
        }
    }
    changed
}

/// Blocking client for one item's DBusMenu object.
#[derive(Clone)]
pub struct DbusMenuClient {
    conn: BusConnection,
    service: String,
    path: String,
    timestamp: Arc<AtomicU32>,
}

impl DbusMenuClient {
    pub fn new(conn: BusConnection, service: impl Into<String>, path: impl Into<String>) -> Self {
        Self {
            conn,
            service: service.into(),
            path: path.into(),
            timestamp: Arc::new(AtomicU32::new(1)),
        }
    }

    pub fn service(&self) -> &str {
        &self.service
    }

    pub fn path(&self) -> &str {
        &self.path
    }

    fn proxy(&self) -> Result<DbusMenuProxyBlocking<'static>> {
        let proxy = DbusMenuProxyBlocking::builder(&self.conn)
            .destination(self.service.clone())?
            .path(self.path.clone())?
            .build()?;
        Ok(proxy)
    }

    /// Fetches the layout rooted at `parent_id`.
    pub fn fetch_layout(&self, parent_id: i32, recursion_depth: i32) -> Result<(u32, MenuItem)> {
        let proxy = self.proxy()?;
        let property_names: [&str; 0] = [];
        let (revision, layout): (u32, OwnedValue) =
            proxy.get_layout(parent_id, recursion_depth, &property_names)?;
        let value = from_owned(&layout);
        parse_layout(revision, &value)
    }

    /// Full tree fetch (depth -1) returning a ready kani-shell menu model.
    pub fn fetch_model(&self) -> Result<DbusMenuModel<DbusMenuClient>> {
        let (revision, root) = self.fetch_layout(0, -1)?;
        let mut model = DbusMenuModel::new(root, self.clone());
        model.revision = revision.max(1);
        Ok(model)
    }

    pub fn about_to_show(&self, id: i32) -> Result<bool> {
        Ok(self.proxy()?.about_to_show(id)?)
    }

    pub fn about_to_close(&self, id: i32) -> Result<()> {
        self.proxy()?.about_to_close(id)?;
        Ok(())
    }

    /// Reads one item property (`GetProperty`).
    pub fn get_property(&self, id: i32, property: &str) -> Result<PropValue> {
        let value: OwnedValue = self.proxy()?.get_property(id, property)?;
        Ok(from_owned(&value))
    }

    /// Sends a raw `Event(id, event_id, variant, timestamp)` call.
    pub fn send_dbus_event(&self, id: i32, event_id: &str, data: i32) -> Result<()> {
        let timestamp = self.timestamp.fetch_add(1, Ordering::Relaxed);
        self.proxy()?.event(id, event_id, zbus::zvariant::Value::from(data), timestamp)?;
        Ok(())
    }
}

impl DbusMenuBackend for DbusMenuClient {
    fn send_event(&mut self, event: &MenuEvent) -> std::result::Result<(), String> {
        let result = match event {
            MenuEvent::Clicked { id, toggled } => {
                // The DBusMenu `clicked` event ignores its variant payload on
                // most implementations; pass the toggle state as a hint.
                self.send_dbus_event(*id, "clicked", i32::from(*toggled))
            }
            MenuEvent::Opened { id } => self.about_to_show(*id).map(|_| ()),
            MenuEvent::Closed { id } => self.about_to_close(*id),
        };
        result.map_err(|err| err.to_string())
    }
}

/// Decodes a `PropertiesChanged`-style map (`HashMap<String, OwnedValue>`) into
/// a [`PropMap`].
pub fn prop_map_from_dbus(map: HashMap<String, OwnedValue>) -> PropMap {
    prop_map_from_hash_map(map)
}

/// Helper kept for tests: calls a DBusMenu method with raw arguments.
pub fn raw_dbusmenu_call<R>(
    conn: &BusConnection,
    service: &str,
    path: &str,
    method: &str,
    body: &(impl serde::Serialize + zvariant::DynamicType),
) -> Result<R>
where
    R: for<'d> zvariant::DynamicDeserialize<'d>,
{
    call_method(conn, service, path, DBUSMENU_INTERFACE, method, body)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(id: i32, props: &[(&str, PropValue)], children: Vec<PropValue>) -> PropValue {
        let mut map = BTreeMap::new();
        for (key, value) in props {
            map.insert((*key).to_string(), value.clone());
        }
        PropValue::Structure(vec![
            PropValue::Int(i64::from(id)),
            PropValue::Map(map),
            PropValue::List(children),
        ])
    }

    fn s(value: &str) -> PropValue {
        PropValue::String(value.into())
    }

    #[test]
    fn strips_mnemonics() {
        assert_eq!(strip_mnemonic("_File"), "File");
        assert_eq!(strip_mnemonic("Save __As"), "Save _As");
        assert_eq!(strip_mnemonic("A_B_C"), "ABC");
    }

    #[test]
    fn parses_recursive_layout_and_properties() {
        let child1 = node(
            1,
            &[
                ("label", s("_Open")),
                ("enabled", PropValue::Bool(true)),
                ("visible", PropValue::Bool(true)),
            ],
            vec![],
        );
        let child2 = node(
            2,
            &[
                ("label", s("Shuffle")),
                ("toggle-type", s("checkmark")),
                ("toggle-state", PropValue::Int(1)),
                ("icon-name", s("media-playlist-shuffle")),
            ],
            vec![],
        );
        let child3 = node(3, &[("type", s("separator"))], vec![]);
        let hidden = node(
            4,
            &[("label", s("Hidden")), ("visible", PropValue::Bool(false))],
            vec![],
        );
        let disabled = node(
            5,
            &[("label", s("Disabled")), ("enabled", PropValue::Bool(false))],
            vec![],
        );
        let root = node(0, &[("children-display", s("submenu"))], vec![child1, child2, child3, hidden, disabled]);
        let (revision, menu) = parse_layout(9, &root).unwrap();
        assert_eq!(revision, 9);
        assert_eq!(menu.id, 0);
        assert_eq!(menu.children.len(), 5);
        assert_eq!(menu.children[0].label, "Open");
        assert_eq!(menu.children[1].kind, MenuItemKind::Checkable);
        assert_eq!(menu.children[1].toggle_state, 1);
        assert_eq!(menu.children[1].icon_name.as_deref(), Some("media-playlist-shuffle"));
        assert_eq!(menu.children[2].kind, MenuItemKind::Separator);
        assert!(!menu.children[3].visible);
        assert!(!menu.children[4].enabled);
        assert!(!menu.children[4].is_clickable());
        let rows = DbusMenuModel::in_memory(menu.clone()).visible_rows();
        assert!(rows.iter().any(|(id, label)| *id == 1 && label == "Open"));
        assert!(rows.iter().any(|(id, _)| *id == 5));
        assert!(rows.iter().any(|(id, _)| *id == 2));
    }

    #[test]
    fn layout_errors_are_reported() {
        assert!(parse_menu_node(&PropValue::Int(1)).is_err());
        let bad = PropValue::Structure(vec![PropValue::String("x".into()), PropValue::Map(BTreeMap::new()), PropValue::List(vec![])]);
        assert!(parse_menu_node(&bad).is_err());
        let short = PropValue::Structure(vec![PropValue::Int(1), PropValue::Map(BTreeMap::new())]);
        assert!(parse_menu_node(&short).is_err());
    }

    #[test]
    fn applies_item_property_updates_and_removals() {
        let mut root = parse_layout(
            1,
            &node(
                0,
                &[],
                vec![node(
                    1,
                    &[
                        ("label", s("Old")),
                        ("enabled", PropValue::Bool(false)),
                        ("toggle-state", PropValue::Int(0)),
                    ],
                    vec![],
                )],
            ),
        )
        .unwrap()
        .1;
        let mut changed = PropMap::new();
        changed.insert("label".into(), s("New __Label"));
        changed.insert("enabled".into(), PropValue::Bool(true));
        changed.insert("toggle-state".into(), PropValue::Int(1));
        changed.insert("icon-name".into(), s("icon"));
        assert!(apply_properties_updated(&mut root, &[(1, changed)], &[]));
        let item = root.find(1).unwrap();
        assert_eq!(item.label, "New _Label");
        assert!(item.enabled);
        assert_eq!(item.kind, MenuItemKind::Checkable);
        assert_eq!(item.toggle_state, 1);
        assert_eq!(item.icon_name.as_deref(), Some("icon"));

        assert!(apply_properties_updated(
            &mut root,
            &[],
            &[(1, vec!["label".into(), "enabled".into(), "icon-name".into()])]
        ));
        let item = root.find(1).unwrap();
        assert_eq!(item.label, "");
        assert!(item.enabled);
        assert_eq!(item.icon_name, None);
        assert!(!apply_properties_updated(&mut root, &[], &[(99, vec!["label".into()])]));
    }

    #[test]
    fn diffs_layouts_and_applies_diff() {
        let old = parse_layout(
            1,
            &node(
                0,
                &[],
                vec![
                    node(1, &[("label", s("One"))], vec![]),
                    node(2, &[("label", s("Two"))], vec![]),
                ],
            ),
        )
        .unwrap()
        .1;
        let new = parse_layout(
            2,
            &node(
                0,
                &[],
                vec![
                    node(1, &[("label", s("One!"))], vec![]),
                    node(3, &[("label", s("Three"))], vec![]),
                ],
            ),
        )
        .unwrap()
        .1;
        let diffs = diff_menu(&old, &new);
        assert_eq!(diffs.len(), 3);
        assert!(matches!(diffs[0], MenuDiff::Removed { parent: 0, id: 2 }));
        assert!(matches!(diffs[1], MenuDiff::Updated { id: 1, .. }));
        assert!(matches!(diffs[2], MenuDiff::Added { parent: 0, .. }));
        assert_eq!(diff_menu(&old, &old), vec![]);

        let mut patched = old.clone();
        assert!(apply_menu_diff(&mut patched, &diffs));
        assert_eq!(patched, new);
        assert!(!apply_menu_diff(&mut patched, &[]));
    }
}
