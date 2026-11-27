//! Offscreen rendering of the dock (`--dump file.png`) for visual checks without a screenshot tool.

use crate::app_icons::AppIcons;
use crate::theme::{FONT_FAMILY, ICON_SIZE};
use crate::{config, desktop::DesktopIndex, items, ui};
use gfx::{Fonts, Pixmap};

const PREVIEW_SCALE: i32 = 2;
const PREVIEW_RUNNING_COUNT: usize = 3;

pub fn dump_png(path: &str) -> Result<(), String> {
    let fonts = Fonts::load(FONT_FAMILY).ok_or("cannot load font")?;
    let index = DesktopIndex::scan();
    let favorites = items::favorites_to_items(&config::favorites(), &index);
    let mut icons = AppIcons::new();
    let icon_px = ICON_SIZE * PREVIEW_SCALE as u32;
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
    ui::paint(&mut pixmap, &fonts, &layout, &views, Some(3), scale);
    pixmap.save_png(path).map_err(|error| error.to_string())
}
