//! System tray: StatusNotifier items and their dbusmenu menus. The D-Bus work runs on a worker
//! thread (`bus`); the main loop only exchanges plain events and commands with it.

mod bus;
mod menu;

pub use bus::spawn;
pub use menu::MenuEntry;

/// How a tray item supplies its icon.
#[derive(Clone, PartialEq, Default)]
pub struct IconSource {
    pub name: String,
    pub theme_path: String,
    /// Largest ARGB32 (network byte order) pixmap offered by the item: (width, height, bytes).
    pub pixmap: Option<(u32, u32, Vec<u8>)>,
}

#[derive(Clone, PartialEq)]
pub struct TrayItem {
    /// Unique registration key (`bus-name/object-path`).
    pub key: String,
    pub title: String,
    /// Application id from the item (`Id`), used to find its .desktop entry.
    pub app_id: String,
    /// libappindicator item: its `Activate` is a no-op, so the app has to be launched instead.
    pub activate_is_noop: bool,
    pub icon: IconSource,
    pub has_menu: bool,
    /// The item only offers a menu (no primary action).
    pub menu_only: bool,
}

/// Messages from the D-Bus thread to the main loop.
pub enum TrayEvent {
    Upsert(TrayItem),
    Remove(String),
    Menu { key: String, entries: Vec<MenuEntry> },
}

/// Requests from the main loop to the D-Bus thread. Coordinates are screen pixels.
pub enum TrayCommand {
    Activate { key: String, x: i32, y: i32 },
    ContextMenu { key: String, x: i32, y: i32 },
    FetchMenu { key: String },
    MenuClick { key: String, id: i32 },
}
