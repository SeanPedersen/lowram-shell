//! Dock items: pinned favorites first, then other running apps; each knows its windows.

use crate::desktop::{DesktopEntry, DesktopIndex};
use crate::toplevels::Toplevel;

pub struct Item {
    pub id: String,
    pub name: String,
    pub icon_name: Option<String>,
    pub exec: Option<String>,
    /// Desktop-file id (stem) when a `.desktop` entry was found; what gets written when pinning.
    desktop_id: Option<String>,
    pub pinned: bool,
    match_keys: Vec<String>,
    /// Indices into the toplevel list.
    pub windows: Vec<usize>,
    pub focused: bool,
}

impl Item {
    fn from_entry(id: &str, entry: Option<DesktopEntry>) -> Self {
        let mut match_keys = vec![id.to_lowercase()];
        let mut item = Self {
            id: id.to_owned(),
            name: id.to_owned(),
            icon_name: Some(id.to_owned()),
            exec: None,
            desktop_id: None,
            pinned: false,
            match_keys: Vec::new(),
            windows: Vec::new(),
            focused: false,
        };
        if let Some(entry) = entry {
            item.desktop_id = Some(entry.stem.clone());
            match_keys.push(entry.stem.to_lowercase());
            match_keys.extend(entry.wm_class.iter().map(|class| class.to_lowercase()));
            if !entry.name.is_empty() {
                item.name = entry.name;
            }
            item.icon_name = entry.icon.or(item.icon_name);
            item.exec = entry.exec;
        }
        match_keys.dedup();
        item.match_keys = match_keys;
        item
    }

    fn matches(&self, app_id: &str) -> bool {
        let wanted = app_id.to_lowercase();
        self.match_keys.contains(&wanted)
    }

    /// Same app identity without windows or focus.
    fn fresh(&self) -> Self {
        Self {
            id: self.id.clone(),
            name: self.name.clone(),
            icon_name: self.icon_name.clone(),
            exec: self.exec.clone(),
            desktop_id: self.desktop_id.clone(),
            pinned: self.pinned,
            match_keys: self.match_keys.clone(),
            windows: Vec::new(),
            focused: false,
        }
    }

    /// Can be written to the favorites file and found again by desktop-file id.
    pub fn can_pin(&self) -> bool {
        self.pinned || self.desktop_id.is_some()
    }

    /// This app as a pinned favorite (id switches to the desktop-file id).
    pub fn as_favorite(&self) -> Self {
        let mut favorite = self.fresh();
        favorite.id = self.desktop_id.clone().unwrap_or_else(|| self.id.clone());
        favorite.pinned = true;
        favorite
    }

    pub fn is_running(&self) -> bool {
        !self.windows.is_empty()
    }
}

pub fn favorites_to_items(favorites: &[String], index: &DesktopIndex) -> Vec<Item> {
    favorites
        .iter()
        .map(|id| Item { pinned: true, ..Item::from_entry(id, index.by_id(id)) })
        .collect()
}

/// Rebuilds window assignments; running apps without a favorite are appended in window order.
pub fn assign_windows(favorites: &[Item], toplevels: &[Toplevel], index: &DesktopIndex) -> Vec<Item> {
    let mut items: Vec<Item> = favorites
        .iter()
        .map(Item::fresh)
        .collect();
    for (window_index, toplevel) in toplevels.iter().enumerate() {
        if !toplevel.done || toplevel.app_id.is_empty() {
            continue;
        }
        let slot = match items.iter().position(|item| item.matches(&toplevel.app_id)) {
            Some(slot) => slot,
            None => {
                items.push(Item::from_entry(&toplevel.app_id, index.by_window_class(&toplevel.app_id)));
                items.len() - 1
            }
        };
        items[slot].windows.push(window_index);
        items[slot].focused |= toplevel.is_activated();
    }
    items
}

/// The window a click should focus: the one after the focused window, cycling.
pub fn window_to_focus(item: &Item, toplevels: &[Toplevel]) -> Option<usize> {
    let focused_position = item.windows.iter().position(|&w| toplevels[w].is_activated());
    let next = focused_position.map_or(0, |position| (position + 1) % item.windows.len());
    item.windows.get(next).copied()
}
