//! Offscreen rendering of the dock (`--dump file.png`) for visual checks without a screenshot tool.

use gfx::AppIcons;
use crate::theme::{FONT_FAMILY, icon_size, ROW_ICON_SIZE};
use crate::window_list::{self, Hit, ListView, WindowRow};
use crate::{config, menu, desktop::DesktopIndex, items, ui};
use gfx::{Fonts, Pixmap};

const PREVIEW_SCALE: i32 = 2;
const PREVIEW_RUNNING_COUNT: usize = 3;

pub fn dump_png(path: &str) -> Result<(), String> {
    let fonts = Fonts::load(FONT_FAMILY).ok_or("cannot load font")?;
    let index = DesktopIndex::scan();
    let favorites = items::favorites_to_items(&config::favorites(), &index);
    let mut icons = AppIcons::new();
    let icon_px = icon_size() * PREVIEW_SCALE as u32;
    for item in &favorites {
        if let Some(name) = item.icon_name.as_deref() {
            icons.ensure(name, icon_px);
        }
    }
    let views: Vec<ui::ItemView> = favorites
        .iter()
        .enumerate()
        .map(|(position, item)| ui::ItemView {
            label: &item.name,
            icon: item.icon_name.as_deref().and_then(|name| icons.get(name, icon_px)),
            running: position < PREVIEW_RUNNING_COUNT,
            focused: position == 1,
        })
        .collect();
    let layout = ui::layout(favorites.len());
    let scale = PREVIEW_SCALE as f32;
    let mut pixmap = Pixmap::new((layout.size.0 * scale).ceil() as u32, (layout.size.1 * scale).ceil() as u32)
        .ok_or("pixmap size")?;
    ui::paint(&mut pixmap, &fonts, &layout, &views, Some(3), Some((1, 1.0)), scale);
    pixmap.save_png(path).map_err(|error| error.to_string())
}

const SAMPLE_TITLES: [(&str, bool, bool); 3] = [
    ("Pull request #42 · lowram-shell — Firefox", true, false),
    ("Inbox (3) — Proton Mail", false, false),
    ("A very long window title that has to be shortened with an ellipsis to fit the list width", false, true),
];

/// Renders the window list popup with sample windows (`--dump-windows file.png`).
pub fn dump_window_list_png(path: &str) -> Result<(), String> {
    let fonts = Fonts::load(FONT_FAMILY).ok_or("cannot load font")?;
    let mut icons = AppIcons::new();
    let icon_px = ROW_ICON_SIZE * PREVIEW_SCALE as u32;
    icons.ensure("firefox", icon_px);
    let rows: Vec<WindowRow> = SAMPLE_TITLES
        .iter()
        .map(|&(title, focused, minimized)| WindowRow { title, focused, minimized })
        .collect();
    let titles: Vec<&str> = rows.iter().map(|row| row.title).collect();
    let layout = window_list::layout(&fonts, &titles);
    let view = ListView { app_name: "Firefox", icon: icons.get("firefox", icon_px), rows: &rows };
    let scale = PREVIEW_SCALE as f32;
    let mut pixmap = Pixmap::new((layout.size.0 * scale).ceil() as u32, (layout.size.1 * scale).ceil() as u32)
        .ok_or("pixmap size")?;
    window_list::paint(&mut pixmap, &fonts, &layout, &view, Some(Hit::Close(1)), scale);
    pixmap.save_png(path).map_err(|error| error.to_string())
}

/// Renders the context menu with sample entries (`--dump-menu file.png`).
pub fn dump_menu_png(path: &str) -> Result<(), String> {
    let fonts = Fonts::load(FONT_FAMILY).ok_or("cannot load font")?;
    let labels = ["Unpin from dock"];
    let layout = menu::layout(&fonts, &labels);
    let scale = PREVIEW_SCALE as f32;
    let mut pixmap = Pixmap::new((layout.size.0 * scale).ceil() as u32, (layout.size.1 * scale).ceil() as u32)
        .ok_or("pixmap size")?;
    menu::paint(&mut pixmap, &fonts, &layout, &labels, Some(0), scale);
    pixmap.save_png(path).map_err(|error| error.to_string())
}
