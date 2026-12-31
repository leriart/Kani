//! DBusMenu (`com.canonical.dbusmenu`) pure model.

pub const DBUSMENU_INTERFACE: &str = "com.canonical.dbusmenu";
pub const DBUSMENU_PATH: &str = "/MenuBar";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MenuItemKind {
    #[default]
    Standard,
    Separator,
    Checkable,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct MenuItem {
    pub id: i32,
    pub label: String,
    pub enabled: bool,
    pub visible: bool,
    pub kind: MenuItemKind,
    /// 0 = unchecked, 1 = checked, -1 = indeterminate (checkable items).
    pub toggle_state: i8,
    pub icon_name: Option<String>,
    pub children: Vec<MenuItem>,
}

impl MenuItem {
    pub fn new(id: i32, label: impl Into<String>) -> Self {
        Self {
            id,
            label: label.into(),
            enabled: true,
            visible: true,
            kind: MenuItemKind::Standard,
            toggle_state: 0,
            icon_name: None,
            children: Vec::new(),
        }
    }

    pub fn separator(id: i32) -> Self {
        Self {
            id,
            kind: MenuItemKind::Separator,
            enabled: false,
            visible: true,
            ..Self::default()
        }
    }

    pub fn checkable(id: i32, label: impl Into<String>, checked: bool) -> Self {
        Self {
            id,
            label: label.into(),
            enabled: true,
            visible: true,
            kind: MenuItemKind::Checkable,
            toggle_state: i8::from(checked),
            icon_name: None,
            children: Vec::new(),
        }
    }

    pub fn find(&self, id: i32) -> Option<&MenuItem> {
        if self.id == id {
            return Some(self);
        }
        self.children.iter().find_map(|child| child.find(id))
    }

    pub fn find_mut(&mut self, id: i32) -> Option<&mut MenuItem> {
        if self.id == id {
            return Some(self);
        }
        self.children.iter_mut().find_map(|child| child.find_mut(id))
    }

    pub fn is_clickable(&self) -> bool {
        self.enabled && self.visible && self.kind != MenuItemKind::Separator
    }

    /// Visible children depth-first.
    pub fn visible_children(&self) -> Vec<&MenuItem> {
        self.children.iter().filter(|c| c.visible).collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuEvent {
    Clicked { id: i32, toggled: bool },
    Opened { id: i32 },
    Closed { id: i32 },
}

/// Injectable transport for `Event`/`AboutToShow` replies on D-Bus.
pub trait DbusMenuBackend {
    fn send_event(&mut self, event: &MenuEvent) -> Result<(), String>;
}

#[derive(Debug, Default)]
pub struct RecordingMenuBackend {
    pub events: Vec<MenuEvent>,
}

impl DbusMenuBackend for RecordingMenuBackend {
    fn send_event(&mut self, event: &MenuEvent) -> Result<(), String> {
        self.events.push(event.clone());
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DbusMenuModel<T: DbusMenuBackend = RecordingMenuBackend> {
    pub root: MenuItem,
    pub revision: u32,
    backend: T,
}

impl<T: DbusMenuBackend> DbusMenuModel<T> {
    pub fn new(root: MenuItem, backend: T) -> Self {
        Self { root, revision: 1, backend }
    }

    pub fn find(&self, id: i32) -> Option<&MenuItem> {
        self.root.find(id)
    }

    /// Handles a click on an item, toggling checkable state and notifying the
    /// backend. Returns false for disabled, hidden, separator or unknown ids.
    pub fn click(&mut self, id: i32) -> bool {
        let Some(item) = self.root.find_mut(id) else {
            return false;
        };
        if !item.is_clickable() {
            return false;
        }
        let toggled = match item.kind {
            MenuItemKind::Checkable => {
                item.toggle_state = if item.toggle_state == 1 { 0 } else { 1 };
                true
            }
            _ => false,
        };
        self.revision = self.revision.wrapping_add(1).max(1);
        let _ = self.backend.send_event(&MenuEvent::Clicked { id, toggled });
        true
    }

    pub fn set_enabled(&mut self, id: i32, enabled: bool) -> bool {
        match self.root.find_mut(id) {
            Some(item) if item.enabled != enabled => {
                item.enabled = enabled;
                self.revision = self.revision.wrapping_add(1).max(1);
                true
            }
            _ => false,
        }
    }

    pub fn set_visible(&mut self, id: i32, visible: bool) -> bool {
        match self.root.find_mut(id) {
            Some(item) if item.visible != visible => {
                item.visible = visible;
                self.revision = self.revision.wrapping_add(1).max(1);
                true
            }
            _ => false,
        }
    }

    pub fn backend(&self) -> &T {
        &self.backend
    }

    pub fn backend_mut(&mut self) -> &mut T {
        &mut self.backend
    }

    /// Flattens visible clickable leaves into `(id, label)` rows (menu layout
    /// convenience for rendering).
    pub fn visible_rows(&self) -> Vec<(i32, String)> {
        fn walk(item: &MenuItem, out: &mut Vec<(i32, String)>) {
            if !item.visible {
                return;
            }
            if item.children.is_empty() {
                if item.kind != MenuItemKind::Separator {
                    out.push((item.id, item.label.clone()));
                }
            } else {
                for child in &item.children {
                    walk(child, out);
                }
            }
        }
        let mut rows = Vec::new();
        for child in &self.root.children {
            walk(child, &mut rows);
        }
        rows
    }
}

impl DbusMenuModel<RecordingMenuBackend> {
    pub fn in_memory(root: MenuItem) -> Self {
        Self::new(root, RecordingMenuBackend::default())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn menu() -> MenuItem {
        let mut root = MenuItem::new(0, "root");
        root.children.push(MenuItem::new(1, "Open"));
        root.children.push(MenuItem::checkable(2, "Enabled", true));
        root.children.push(MenuItem::separator(3));
        let mut disabled = MenuItem::new(4, "Disabled");
        disabled.enabled = false;
        root.children.push(disabled);
        let mut hidden = MenuItem::new(5, "Hidden");
        hidden.visible = false;
        root.children.push(hidden);
        root
    }

    #[test]
    fn clicking_toggles_checkable_and_respects_flags() {
        let mut model = DbusMenuModel::in_memory(menu());
        assert!(model.click(1));
        assert!(model.click(2));
        assert_eq!(model.find(2).unwrap().toggle_state, 0);
        assert!(model.click(2));
        assert_eq!(model.find(2).unwrap().toggle_state, 1);
        assert!(!model.click(3), "separator");
        assert!(!model.click(4), "disabled");
        assert!(!model.click(5), "hidden");
        assert!(!model.click(999), "unknown");
        assert_eq!(
            model.backend().events,
            vec![
                MenuEvent::Clicked { id: 1, toggled: false },
                MenuEvent::Clicked { id: 2, toggled: true },
                MenuEvent::Clicked { id: 2, toggled: true },
            ]
        );
        assert_eq!(model.revision, 4);
    }

    #[test]
    fn property_changes_bump_revision_and_rows_hide_invisible() {
        let mut model = DbusMenuModel::in_memory(menu());
        assert!(model.set_enabled(4, true));
        assert!(!model.set_enabled(4, true));
        assert!(model.set_visible(5, true));
        assert_eq!(model.revision, 3);
        let rows = model.visible_rows();
        assert!(rows.iter().any(|(id, label)| *id == 4 && label == "Disabled"));
        assert!(rows.iter().any(|(id, _)| *id == 5));
        assert!(!rows.iter().any(|(id, _)| *id == 3));
        assert_eq!(model.root.visible_children().len(), 5);
        assert!(model.root.find(2).unwrap().is_clickable());
    }
}
