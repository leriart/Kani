//! Data bridge from parsed DBusMenu trees ([`crate::services::dbusmenu`]) to
//! the Quickshell `QsMenu*` representation used by `QsMenuOpener` and
//! `DBusMenuHandle`.

use crate::services::dbusmenu::{DbusMenuBackend, DbusMenuModel, MenuItem, MenuItemKind};

/// `QsMenuButtonType` values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum QsMenuButtonType {
    #[default]
    None,
    CheckBox,
    RadioButton,
}

impl QsMenuButtonType {
    pub fn as_i32(self) -> i32 {
        match self {
            Self::None => 0,
            Self::CheckBox => 1,
            Self::RadioButton => 2,
        }
    }
}

/// One node in the QML-facing QsMenu data tree.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct QsMenuEntryData {
    pub id: i32,
    pub text: String,
    pub icon: String,
    pub enabled: bool,
    pub visible: bool,
    pub is_separator: bool,
    pub has_children: bool,
    pub button_type: QsMenuButtonType,
    /// `-1` no toggle, `0` unchecked, `1` checked, `2` indeterminate.
    pub check_state: i32,
    pub children: Vec<QsMenuEntryData>,
}

impl QsMenuEntryData {
    /// Converts a parsed DBusMenu item (and its subtree) into QsMenu data.
    pub fn from_menu_item(item: &MenuItem) -> Self {
        let is_separator = item.kind == MenuItemKind::Separator;
        let has_children = !item.children.is_empty();
        let (button_type, check_state) = match item.kind {
            MenuItemKind::Separator => (QsMenuButtonType::None, -1),
            MenuItemKind::Standard => {
                if has_children {
                    (QsMenuButtonType::None, -1)
                } else {
                    (QsMenuButtonType::None, -1)
                }
            }
            MenuItemKind::Checkable => (
                QsMenuButtonType::CheckBox,
                match item.toggle_state {
                    -1 => 2,
                    1 => 1,
                    _ => 0,
                },
            ),
        };
        Self {
            id: item.id,
            text: item.label.clone(),
            icon: item.icon_name.clone().unwrap_or_default(),
            enabled: item.enabled,
            visible: item.visible,
            is_separator,
            has_children,
            button_type,
            check_state,
            children: item.children.iter().map(Self::from_menu_item).collect(),
        }
    }

    pub fn find(&self, id: i32) -> Option<&QsMenuEntryData> {
        if self.id == id {
            return Some(self);
        }
        self.children.iter().find_map(|child| child.find(id))
    }

    pub fn find_mut(&mut self, id: i32) -> Option<&mut QsMenuEntryData> {
        if self.id == id {
            return Some(self);
        }
        self.children.iter_mut().find_map(|child| child.find_mut(id))
    }

    /// Visible child entries.
    pub fn visible_children(&self) -> Vec<&QsMenuEntryData> {
        self.children.iter().filter(|child| child.visible).collect()
    }

    pub fn is_clickable(&self) -> bool {
        self.enabled && self.visible && !self.is_separator
    }
}

/// Menu data bridge with an open submenu stack, mirroring `QsMenuOpener`
/// behaviour without any QML/object ownership concerns.
#[derive(Debug, Clone, PartialEq)]
pub struct QsMenuModel {
    pub root: QsMenuEntryData,
    pub revision: u32,
    pub opened: bool,
    /// Ids of the currently open submenu chain (root excluded).
    pub stack: Vec<i32>,
}

impl QsMenuModel {
    pub fn new(root: QsMenuEntryData, revision: u32) -> Self {
        Self {
            root,
            revision: revision.max(1),
            opened: false,
            stack: Vec::new(),
        }
    }

    pub fn from_menu_item(item: &MenuItem, revision: u32) -> Self {
        Self::new(QsMenuEntryData::from_menu_item(item), revision)
    }

    pub fn current(&self) -> &QsMenuEntryData {
        let mut current = &self.root;
        for id in &self.stack {
            match current.find(*id) {
                Some(entry) => current = entry,
                None => break,
            }
        }
        current
    }

    /// Child entries for the currently open menu level, filtered to visible
    /// rows.
    pub fn current_children(&self) -> Vec<&QsMenuEntryData> {
        let current = self.current();
        if current.has_children {
            current.visible_children()
        } else {
            Vec::new()
        }
    }

    pub fn open(&mut self) {
        self.opened = true;
    }

    pub fn close(&mut self) {
        self.opened = false;
        self.stack.clear();
    }

    pub fn open_child(&mut self, id: i32) -> bool {
        let Some(entry) = self.current().find(id).cloned() else {
            return false;
        };
        if !entry.enabled || !entry.visible || !entry.has_children {
            return false;
        }
        self.stack.push(id);
        self.opened = true;
        true
    }

    pub fn close_child(&mut self) -> bool {
        let removed = self.stack.pop();
        if self.stack.is_empty() {
            self.opened = false;
        }
        removed.is_some()
    }

    pub fn entry(&self, id: i32) -> Option<&QsMenuEntryData> {
        self.root.find(id)
    }

    /// Returns the action associated with a clickable leaf.
    pub fn action_for(&self, id: i32) -> Option<(i32, String)> {
        let entry = self.root.find(id)?;
        entry
            .is_clickable()
            .then(|| (entry.id, entry.text.clone()))
    }
}

/// Convenience wrapper tying a [`DbusMenuModel`] to a `QsMenuModel`.
#[derive(Debug, Clone, PartialEq)]
pub struct QsMenuBridge {
    pub qs: QsMenuModel,
}

impl QsMenuBridge {
    pub fn from_dbus_model<T: DbusMenuBackend>(model: &DbusMenuModel<T>) -> Self {
        Self {
            qs: QsMenuModel::from_menu_item(&model.root, model.revision),
        }
    }

    /// Updates the data tree from a new DBus menu model.
    pub fn update_from<T: DbusMenuBackend>(&mut self, model: &DbusMenuModel<T>) -> bool {
        let next = QsMenuModel {
            root: QsMenuEntryData::from_menu_item(&model.root),
            revision: model.revision,
            opened: self.qs.opened,
            stack: self.qs.stack.clone(),
        };
        let changed = next.root != self.qs.root || next.revision != self.qs.revision;
        self.qs = next;
        changed
    }
}

impl From<&MenuItem> for QsMenuEntryData {
    fn from(item: &MenuItem) -> Self {
        Self::from_menu_item(item)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::services::dbusmenu::MenuItem;

    fn tree() -> MenuItem {
        let mut root = MenuItem::new(0, "root");
        let mut file = MenuItem::new(1, "File");
        file.children.push(MenuItem::new(2, "Open"));
        let mut check = MenuItem::checkable(3, "Shuffle", true);
        check.kind = MenuItemKind::Checkable;
        root.children.push(file);
        root.children.push(check);
        root.children.push(MenuItem::separator(4));
        let mut hidden = MenuItem::new(5, "Hidden");
        hidden.visible = false;
        root.children.push(hidden);
        root
    }

    #[test]
    fn converts_dbmenu_tree_to_qsmenu_data() {
        let entry = QsMenuEntryData::from_menu_item(&tree());
        assert_eq!(entry.children.len(), 4);
        assert!(entry.children[0].has_children);
        assert_eq!(entry.children[0].children[0].text, "Open");
        assert_eq!(entry.children[1].button_type, QsMenuButtonType::CheckBox);
        assert_eq!(entry.children[1].check_state, 1);
        assert!(entry.children[2].is_separator);
        assert!(!entry.children[3].visible);
        assert_eq!(entry.visible_children().len(), 3);
        assert!(!entry.children[2].is_clickable());
        assert_eq!(entry.find(2).unwrap().text, "Open");
    }

    #[test]
    fn opener_stack_and_actions_follow_visible_enabled_children() {
        let mut model = QsMenuModel::from_menu_item(&tree(), 7);
        assert!(!model.opened);
        model.open();
        assert!(model.opened);
        assert_eq!(model.current_children().len(), 3);
        assert!(model.open_child(1));
        assert_eq!(model.current().id, 1);
        assert_eq!(model.current_children().len(), 1);
        assert!(model.close_child());
        assert!(!model.opened);
        assert!(!model.open_child(5), "hidden entry cannot open");
        assert!(!model.open_child(4), "separator cannot open");
        assert_eq!(model.action_for(2), Some((2, "Open".into())));
        assert_eq!(model.action_for(5), None);
        model.close();
        assert!(!model.opened);
    }
}
