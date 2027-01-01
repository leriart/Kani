// SPDX-License-Identifier: AGPL-3.0-only
//! StatusNotifierWatcher / StatusNotifierItem / DBusMenu adapter.
//!
//! The service keeps kani-shell's pure [`SystemTrayModel`] and one
//! [`DbusMenuModel`] per item up to date from D-Bus signals. All model
//! mutation happens on the caller's thread through [`TrayService::tick`];
//! the background pump only decodes bus messages into a channel.

pub mod item;
pub mod menu;
pub mod proxy;

use std::collections::{BTreeMap, BTreeSet, HashMap};

use kani_shell::services::{
    DbusMenuModel, StatusNotifierItem,
    SystemTrayModel, TrayCategory, TrayEvent, TrayStatus,
};
use zbus::message::Message;
use zbus::zvariant::OwnedValue;

use crate::bus::{
    BusConnection, connect_address as bus_connect_address, connect_session as bus_connect_session,
    get_all_properties, is_unknown_method,
};
use crate::error::{DbusExtraError, Result};
use crate::pump::{EventPump, run_signal_pump};
use crate::tray::menu::{DbusMenuClient, apply_properties_updated, prop_map_from_dbus};
use crate::tray::proxy::{
    ACTIVATE_WITH_TOKEN_METHOD, DBUSMENU_INTERFACE, ITEM_INTERFACE, StatusNotifierItemProxyBlocking,
    StatusNotifierWatcherProxyBlocking, WATCHER_INTERFACE, WATCHER_PATH, WATCHER_SERVICE,
};
use crate::value::PropMap;

pub use item::{ItemAddress, parse_item_properties, parse_registered_item};
pub use menu::{MenuDiff, diff_menu, parse_layout};

/// Events surfaced by [`TrayService::tick`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrayServiceEvent {
    /// Event from the kani-shell tray model (item added/removed, status,
    /// activation).
    Tray(TrayEvent),
    /// An item's properties were refreshed (title/icon/tooltip/menu path).
    ItemUpdated { id: String },
    /// A DBusMenu layout for an item changed.
    MenuUpdated { id: String, revision: u32 },
    /// A DBusMenu `ItemActivationRequested` signal arrived.
    MenuActivationRequested { id: String, item_id: i32 },
}

#[derive(Debug, Clone, PartialEq)]
enum TrayRawEvent {
    ItemRegistered(String),
    ItemUnregistered(String),
    ItemRefresh { sender: String, path: String },
    ItemStatus { sender: String, path: String, status: Option<String> },
    MenuLayoutUpdated { sender: String, path: String, revision: u32, parent: i32 },
    MenuItemsUpdated { sender: String, path: String, updated: Vec<(i32, PropMap)>, removed: Vec<(i32, Vec<String>)> },
    MenuActivationRequested { sender: String, path: String, id: i32, timestamp: u32 },
}

fn decode_tray_message(message: &Message) -> Option<TrayRawEvent> {
    let interface = message.header().interface()?.to_string();
    let member = message.header().member()?.to_string();
    let sender = message.header().sender().map(|s| s.to_string()).unwrap_or_default();
    let path = message.header().path().map(|p| p.to_string()).unwrap_or_default();
    let body = message.body();
    match interface.as_str() {
        WATCHER_INTERFACE => match member.as_str() {
            "StatusNotifierItemRegistered" => {
                body.deserialize::<String>().ok().map(TrayRawEvent::ItemRegistered)
            }
            "StatusNotifierItemUnregistered" => {
                body.deserialize::<String>().ok().map(TrayRawEvent::ItemUnregistered)
            }
            _ => None,
        },
        ITEM_INTERFACE => match member.as_str() {
            "NewStatus" => Some(TrayRawEvent::ItemStatus {
                sender,
                path,
                status: body.deserialize::<String>().ok(),
            }),
            "NewTitle" | "NewIcon" | "NewAttentionIcon" | "NewOverlayIcon" | "NewToolTip"
            | "NewMenu" => Some(TrayRawEvent::ItemRefresh { sender, path }),
            _ => None,
        },
        DBUSMENU_INTERFACE => match member.as_str() {
            "LayoutUpdated" => {
                let (revision, parent) = body.deserialize::<(u32, i32)>().ok()?;
                Some(TrayRawEvent::MenuLayoutUpdated { sender, path, revision, parent })
            }
            "ItemsPropertiesUpdated" => {
                let (updated_raw, removed_raw): (
                    Vec<(i32, HashMap<String, OwnedValue>)>,
                    Vec<(i32, HashMap<String, OwnedValue>)>,
                ) = body.deserialize().ok()?;
                let updated = updated_raw
                    .into_iter()
                    .map(|(id, map)| (id, prop_map_from_dbus(map)))
                    .collect();
                let removed = removed_raw
                    .into_iter()
                    .map(|(id, map)| (id, map.into_keys().collect()))
                    .collect();
                Some(TrayRawEvent::MenuItemsUpdated { sender, path, updated, removed })
            }
            "ItemActivationRequested" => {
                let (id, timestamp) = body.deserialize::<(i32, u32)>().ok()?;
                Some(TrayRawEvent::MenuActivationRequested { sender, path, id, timestamp })
            }
            _ => None,
        },
        _ => None,
    }
}

/// Session-bus StatusNotifier host and tray model.
pub struct TrayService {
    conn: BusConnection,
    model: SystemTrayModel,
    menus: BTreeMap<String, DbusMenuModel<DbusMenuClient>>,
    addresses: BTreeMap<String, ItemAddress>,
    entries: BTreeMap<String, String>,
    pump: Option<EventPump<TrayRawEvent>>,
    last_error: Option<String>,
}

impl TrayService {
    /// Creates a service from an existing connection. Does not perform any
    /// D-Bus method call synchronously; call [`TrayService::initialize`] or
    /// [`TrayService::refresh`] to register the host and load current items.
    pub fn new(conn: BusConnection) -> Self {
        let async_conn = conn.inner().clone();
        let pump = EventPump::spawn("kani-tray-pump", async_conn, move |conn, tx, stop| async move {
            run_signal_pump(
                &conn,
                &[WATCHER_INTERFACE, ITEM_INTERFACE, DBUSMENU_INTERFACE],
                stop,
                tx,
                |message: &Message| decode_tray_message(message),
            )
            .await
        });
        Self {
            conn,
            model: SystemTrayModel::new(),
            menus: BTreeMap::new(),
            addresses: BTreeMap::new(),
            entries: BTreeMap::new(),
            pump: Some(pump),
            last_error: None,
        }
    }

    /// Connects to the session bus and creates the service (no synchronous
    /// watcher call yet).
    pub fn connect_session() -> Result<Self> {
        Ok(Self::new(bus_connect_session()?))
    }

    /// Connects to an explicit bus address and creates the service.
    pub fn connect_address(address: &str) -> Result<Self> {
        Ok(Self::new(bus_connect_address(address)?))
    }

    /// Registers this process as a StatusNotifier host (best effort) and
    /// loads all currently registered items.
    pub fn initialize(&mut self) -> Result<()> {
        let watcher = self.watcher_proxy()?;
        let host = self
            .conn
            .unique_name()
            .map(|name| name.to_string())
            .unwrap_or_else(|| "kani".to_string());
        let _ = watcher.register_status_notifier_host(&host);
        self.refresh()
    }

    fn watcher_proxy(&self) -> Result<StatusNotifierWatcherProxyBlocking<'static>> {
        Ok(StatusNotifierWatcherProxyBlocking::builder(&self.conn)
            .destination(WATCHER_SERVICE)?
            .path(WATCHER_PATH)?
            .build()?)
    }

    fn item_proxy(&self, address: &ItemAddress) -> Result<StatusNotifierItemProxyBlocking<'static>> {
        Ok(StatusNotifierItemProxyBlocking::builder(&self.conn)
            .destination(address.bus_name.clone())?
            .path(address.object_path.clone())?
            .build()?)
    }

    /// Reads the watcher's registered items and synchronizes the local model.
    pub fn refresh(&mut self) -> Result<()> {
        let watcher = self.watcher_proxy()?;
        let entries = watcher.registered_status_notifier_items()?;
        let current: BTreeSet<String> = entries.iter().cloned().collect();
        let stale: Vec<String> = self
            .entries
            .keys()
            .filter(|entry| !current.contains(*entry))
            .cloned()
            .collect();
        for entry in stale {
            self.unregister_entry(&entry);
        }
        for entry in entries {
            self.load_item_entry(&entry)?;
        }
        Ok(())
    }

    fn load_item_entry(&mut self, entry: &str) -> Result<()> {
        let Some(address) = parse_registered_item(entry) else {
            return Ok(());
        };
        let id = self.load_item_address(address)?;
        self.entries.insert(entry.to_string(), id);
        Ok(())
    }

    fn load_item_address(&mut self, address: ItemAddress) -> Result<String> {
        let props = get_all_properties(
            &self.conn,
            &address.bus_name,
            &address.object_path,
            ITEM_INTERFACE,
        )?;
        let item = parse_item_properties(&address.bus_name, &address.object_path, &props);
        let id = item.id.clone();
        self.model.add_item(item.clone());
        if let Some(previous) = self.addresses.insert(id.clone(), address.clone())
            && previous != address
        {
            // Drop stale watcher entry mappings pointing at the old address.
            self.entries.retain(|_, mapped| mapped != &id);
        }
        match item.menu_path {
            Some(menu_path) => {
                let client = DbusMenuClient::new(self.conn.clone(), address.bus_name.clone(), menu_path);
                match client.fetch_model() {
                    Ok(menu) => {
                        self.menus.insert(id.clone(), menu);
                    }
                    Err(err) => {
                        self.menus.remove(&id);
                        self.last_error = Some(err.to_string());
                    }
                }
            }
            None => {
                self.menus.remove(&id);
            }
        }
        Ok(id)
    }

    fn unregister_entry(&mut self, entry: &str) {
        let Some(id) = self.entries.remove(entry) else {
            return;
        };
        if self.entries.values().any(|mapped| mapped == &id) {
            return;
        }
        self.addresses.remove(&id);
        self.menus.remove(&id);
        self.model.remove_item(&id);
    }

    fn find_item_by_address(&self, sender: &str, path: &str) -> Option<String> {
        let wanted = normalize_address(sender, path);
        self.addresses
            .iter()
            .find(|(_, address)| normalize_address(&address.bus_name, &address.object_path) == wanted)
            .map(|(id, _)| id.clone())
    }

    fn find_item_for_menu(&self, sender: &str, menu_path: &str) -> Option<String> {
        let mut fallback = None;
        for (id, address) in &self.addresses {
            let Some(item) = self.model.item(id) else { continue };
            if item.menu_path.as_deref() != Some(menu_path) {
                continue;
            }
            if address.bus_name == sender {
                return Some(id.clone());
            }
            if fallback.is_none() {
                fallback = Some(id.clone());
            }
        }
        fallback
    }

    /// Drains pump events, applies them to the local model and returns model
    /// and service events. Bus errors are stored in [`Self::last_error`] and
    /// do not discard events already decoded.
    pub fn tick(&mut self) -> Vec<TrayServiceEvent> {
        let mut out = Vec::new();
        let raw_events: Vec<_> = self
            .pump
            .as_ref()
            .map(|pump| pump.drain())
            .unwrap_or_default();
        for item in raw_events {
            match item {
                Ok(raw) => self.handle_raw(raw, &mut out),
                Err(err) => self.last_error = Some(err),
            }
        }
        for event in self.model.drain_events() {
            out.push(TrayServiceEvent::Tray(event));
        }
        out
    }

    fn handle_raw(&mut self, raw: TrayRawEvent, out: &mut Vec<TrayServiceEvent>) {
        match raw {
            TrayRawEvent::ItemRegistered(entry) => {
                if let Err(err) = self.load_item_entry(&entry) {
                    self.last_error = Some(err.to_string());
                }
            }
            TrayRawEvent::ItemUnregistered(entry) => {
                self.unregister_entry(&entry);
            }
            TrayRawEvent::ItemRefresh { sender, path } => {
                if let Some(id) = self.find_item_by_address(&sender, &path) {
                    if let Some(address) = self.addresses.get(&id).cloned() {
                        match self.load_item_address(address) {
                            Ok(_) => out.push(TrayServiceEvent::ItemUpdated { id }),
                            Err(err) => self.last_error = Some(err.to_string()),
                        }
                    }
                } else {
                    // Some items register with a well-known bus name and
                    // signal from the unique name (or a path-only watcher
                    // entry); try to load the address directly.
                    let address = ItemAddress::new(sender, path);
                    match self.load_item_address(address) {
                        Ok(id) => out.push(TrayServiceEvent::ItemUpdated { id }),
                        Err(err) => self.last_error = Some(err.to_string()),
                    }
                }
            }
            TrayRawEvent::ItemStatus { sender, path, status } => {
                let Some(id) = self.find_item_by_address(&sender, &path) else {
                    return;
                };
                if let Some(status) = status {
                    self.model.set_status(&id, TrayStatus::parse(&status));
                } else if let Some(address) = self.addresses.get(&id).cloned() {
                    match self.load_item_address(address) {
                        Ok(_) => out.push(TrayServiceEvent::ItemUpdated { id }),
                        Err(err) => self.last_error = Some(err.to_string()),
                    }
                }
            }
            TrayRawEvent::MenuLayoutUpdated { sender, path, revision, parent } => {
                let Some(id) = self.find_item_for_menu(&sender, &path) else {
                    return;
                };
                let client = self
                    .menus
                    .get(&id)
                    .map(|menu| menu.backend().clone())
                    .unwrap_or_else(|| DbusMenuClient::new(self.conn.clone(), sender, path));
                match client.fetch_layout(0, -1) {
                    Ok((fetched_revision, root)) => {
                        let revision = revision.max(fetched_revision).max(1);
                        if let Some(menu) = self.menus.get_mut(&id) {
                            if menu.root != root || menu.revision != revision || parent == 0 {
                                menu.root = root;
                                menu.revision = revision;
                                out.push(TrayServiceEvent::MenuUpdated { id, revision });
                            }
                        } else {
                            let mut menu = DbusMenuModel::new(root, client);
                            menu.revision = revision;
                            self.menus.insert(id.clone(), menu);
                            out.push(TrayServiceEvent::MenuUpdated { id, revision });
                        }
                    }
                    Err(err) => self.last_error = Some(err.to_string()),
                }
            }
            TrayRawEvent::MenuItemsUpdated { sender, path, updated, removed } => {
                let Some(id) = self.find_item_for_menu(&sender, &path) else {
                    return;
                };
                if let Some(menu) = self.menus.get_mut(&id)
                    && apply_properties_updated(&mut menu.root, &updated, &removed)
                {
                    menu.revision = menu.revision.wrapping_add(1).max(1);
                    out.push(TrayServiceEvent::MenuUpdated { id, revision: menu.revision });
                }
            }
            TrayRawEvent::MenuActivationRequested { sender, path, id: item_id, timestamp: _ } => {
                if let Some(id) = self.find_item_for_menu(&sender, &path) {
                    out.push(TrayServiceEvent::MenuActivationRequested { id, item_id });
                }
            }
        }
    }

    /// Access the kani-shell tray model.
    pub fn model(&self) -> &SystemTrayModel {
        &self.model
    }

    pub fn model_mut(&mut self) -> &mut SystemTrayModel {
        &mut self.model
    }

    pub fn items(&self) -> impl Iterator<Item = &StatusNotifierItem> {
        self.model.items()
    }

    pub fn item(&self, id: &str) -> Option<&StatusNotifierItem> {
        self.model.item(id)
    }

    pub fn item_address(&self, id: &str) -> Option<&ItemAddress> {
        self.addresses.get(id)
    }

    pub fn menu(&self, id: &str) -> Option<&DbusMenuModel<DbusMenuClient>> {
        self.menus.get(id)
    }

    pub fn menu_mut(&mut self, id: &str) -> Option<&mut DbusMenuModel<DbusMenuClient>> {
        self.menus.get_mut(id)
    }

    /// Converts the item's DBusMenu tree into the QML-facing QsMenu data
    /// bridge model.
    pub fn qsmenu(&self, id: &str) -> Option<kani_shell::services::qsmenu::QsMenuModel> {
        let menu = self.menus.get(id)?;
        Some(kani_shell::services::qsmenu::QsMenuModel::from_menu_item(
            &menu.root,
            menu.revision,
        ))
    }

    /// Convenience accessor for one QsMenu entry on an item's menu.
    pub fn qsmenu_entry(
        &self,
        id: &str,
        item_id: i32,
    ) -> Option<kani_shell::services::qsmenu::QsMenuEntryData> {
        self.qsmenu(id)?.entry(item_id).cloned()
    }

    /// Last non-fatal error observed while applying pump events/fetching.
    pub fn last_error(&self) -> Option<&str> {
        self.last_error.as_deref()
    }

    pub fn take_last_error(&mut self) -> Option<String> {
        self.last_error.take()
    }

    /// Returns true if the background pump thread is alive.
    pub fn pump_running(&self) -> bool {
        self.pump.as_ref().is_some_and(EventPump::is_running)
    }

    /// Activates an item (primary click) and records the activation in the
    /// tray model.
    pub fn activate(&mut self, id: &str, x: i32, y: i32) -> Result<bool> {
        self.activate_with_token(id, x, y, None)
    }

    /// Like [`Self::activate`], forwarding an optional XDG activation token
    /// through the optional `ActivateWithToken` extension when available.
    pub fn activate_with_token(
        &mut self,
        id: &str,
        x: i32,
        y: i32,
        token: Option<&str>,
    ) -> Result<bool> {
        let Some(address) = self.addresses.get(id).cloned() else {
            return Ok(false);
        };
        self.item_proxy(&address)?.activate(x, y)?;
        if let Some(token) = token.filter(|token| !token.is_empty()) {
            let _ = activate_with_token_extension(&self.conn, &address, x, y, token);
        }
        self.model.activate(id, false, x, y);
        Ok(true)
    }

    /// Secondary activation (usually middle click).
    pub fn secondary_activate(&mut self, id: &str, x: i32, y: i32) -> Result<bool> {
        let Some(address) = self.addresses.get(id).cloned() else {
            return Ok(false);
        };
        self.item_proxy(&address)?.secondary_activate(x, y)?;
        self.model.activate(id, true, x, y);
        Ok(true)
    }

    /// Requests the item's context menu or alternate action.
    pub fn context_menu(
        &mut self,
        id: &str,
        x: i32,
        y: i32,
        token: Option<&str>,
    ) -> Result<bool> {
        let Some(address) = self.addresses.get(id).cloned() else {
            return Ok(false);
        };
        self.item_proxy(&address)?.context_menu(x, y)?;
        if let Some(token) = token.filter(|token| !token.is_empty()) {
            let _ = activate_with_token_extension(&self.conn, &address, x, y, token);
        }
        Ok(true)
    }

    /// Scrolls over an item (horizontal maps to `"horizontal"` orientation).
    pub fn scroll(&mut self, id: &str, delta: i32, horizontal: bool) -> Result<bool> {
        let Some(address) = self.addresses.get(id).cloned() else {
            return Ok(false);
        };
        let orientation = if horizontal { "horizontal" } else { "vertical" };
        self.item_proxy(&address)?.scroll(delta, orientation)?;
        Ok(true)
    }

    /// Clicks a menu item in the local DBusMenu model; checkable state is
    /// toggled and an `Event(id, "clicked", ...)` call is sent through the
    /// model backend.
    pub fn menu_click(&mut self, id: &str, item_id: i32) -> Result<bool> {
        let Some(menu) = self.menus.get_mut(id) else {
            return Err(DbusExtraError::NotFound(format!("menu for tray item {id}")));
        };
        Ok(menu.click(item_id))
    }

    /// Calls `AboutToShow` on the item's menu and returns whether the server
    /// requests a layout refresh.
    pub fn menu_about_to_show(&mut self, id: &str, item_id: i32) -> Result<bool> {
        let Some(menu) = self.menus.get(id) else {
            return Err(DbusExtraError::NotFound(format!("menu for tray item {id}")));
        };
        let needs_update = menu.backend().about_to_show(item_id)?;
        Ok(needs_update)
    }

    /// Opens (sends `AboutToShow`) the item's root menu.
    pub fn open_menu(&mut self, id: &str) -> Result<bool> {
        self.menu_about_to_show(id, 0)
    }

    /// Closes the menu (sends `AboutToClose` on the root).
    pub fn close_menu(&mut self, id: &str) -> Result<()> {
        let Some(menu) = self.menus.get(id) else {
            return Err(DbusExtraError::NotFound(format!("menu for tray item {id}")));
        };
        menu.backend().about_to_close(0)?;
        Ok(())
    }
}

/// Normalizes bus name/path pairs so unique and well-known names compare
/// reliably when they are identical strings.
fn normalize_address(bus_name: &str, path: &str) -> String {
    format!("{bus_name}{path}")
}

fn activate_with_token_extension(
    conn: &BusConnection,
    address: &ItemAddress,
    x: i32,
    y: i32,
    token: &str,
) -> Result<()> {
    let result: Result<()> = (|| {
        conn.call_method(
            Some(address.bus_name.as_str()),
            address.object_path.as_str(),
            Some(ITEM_INTERFACE),
            ACTIVATE_WITH_TOKEN_METHOD,
            &(x, y, token),
        )?;
        Ok(())
    })();
    match result {
        Ok(()) => Ok(()),
        Err(err) if is_unknown_method(&err) => Ok(()),
        Err(err) => Err(err),
    }
}

/// Helper for callers that need to show a tray tooltip string consistently.
pub fn tooltip_line(item: &StatusNotifierItem) -> String {
    let mut line = item.tooltip_title.clone();
    if !item.tooltip_description.is_empty() {
        if !line.is_empty() {
            line.push_str(" — ");
        }
        line.push_str(&item.tooltip_description);
    }
    line
}

/// Silences unused-import warnings for constants re-exported for consumers.
pub fn tray_category_name(category: TrayCategory) -> &'static str {
    match category {
        TrayCategory::ApplicationStatus => "ApplicationStatus",
        TrayCategory::Communications => "Communications",
        TrayCategory::SystemServices => "SystemServices",
        TrayCategory::Hardware => "Hardware",
    }
}

pub use crate::value::PropValue;

// Compile-time checks that unused imports above remain intentional API hooks.
const _: &str = WATCHER_SERVICE;
const _: &str = ACTIVATE_WITH_TOKEN_METHOD;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::value::PropValue;

    fn item_props(id: &str, status: &str, menu: &str) -> PropMap {
        let mut map = PropMap::new();
        map.insert("Id".into(), PropValue::String(id.into()));
        map.insert("Title".into(), PropValue::String(format!("Title {id}")));
        map.insert("Status".into(), PropValue::String(status.into()));
        map.insert("IconName".into(), PropValue::String("icon".into()));
        map.insert("Menu".into(), PropValue::String(menu.into()));
        map
    }

    #[test]
    fn tooltip_line_combines_title_and_description() {
        let mut item = StatusNotifierItem::new("a", ":1.1");
        item.tooltip_title = "Title".into();
        item.tooltip_description = "Details".into();
        assert_eq!(tooltip_line(&item), "Title — Details");
        item.tooltip_description.clear();
        assert_eq!(tooltip_line(&item), "Title");
        assert_eq!(tray_category_name(TrayCategory::Hardware), "Hardware");
        assert!(crate::tray::menu::is_dbusmenu_interface(DBUSMENU_INTERFACE));
        assert!(!crate::tray::menu::is_dbusmenu_interface(ITEM_INTERFACE));
    }

    #[test]
    fn item_property_snapshot_maps_into_tray_model() {
        let props = item_props("app", "NeedsAttention", "/MenuBar");
        let item = parse_item_properties(":1.9", "/StatusNotifierItem", &props);
        let mut model = SystemTrayModel::new();
        model.add_item(item.clone());
        assert!(model.set_status("app", TrayStatus::Passive));
        model.set_status("app", TrayStatus::NeedsAttention);
        let events = model.drain_events();
        assert_eq!(events[0], TrayEvent::ItemAdded("app".into()));
        assert_eq!(
            events[1],
            TrayEvent::StatusChanged { id: "app".into(), status: TrayStatus::Passive }
        );
        assert_eq!(model.item("app").unwrap().title, "Title app");
    }

    #[test]
    fn tray_raw_event_helpers_are_pure() {
        let addr = ItemAddress::new(":1.5", "/StatusNotifierItem");
        assert_eq!(normalize_address(&addr.bus_name, &addr.object_path), ":1.5/StatusNotifierItem");
        let parsed = parse_registered_item(":1.5/StatusNotifierItem").unwrap();
        assert_eq!(parsed, addr);
        let props = item_props("x", "Active", "/");
        let item = parse_item_properties(":1.5", "/StatusNotifierItem", &props);
        assert_eq!(item.menu_path, None);
    }
}
