//! Offscreen rendering of the bar (`--dump file.png`) for visual checks without a screenshot tool.

use crate::theme::{BAR_HEIGHT, FONT_FAMILY, ICON_DIRS};
use crate::ui::{self, Content, Painter};
use crate::{bartext, calendar, calendar_ui, clock, status, system_bus};
use gfx::{Fonts, Icons, Pixmap};
use std::path::PathBuf;

const PREVIEW_SCALE: f32 = 2.0;
const PREVIEW_WIDTH: f32 = 1920.0;
const PREVIEW_TEXT: &str = "MAP THE WEB using TAGTREE";

pub fn dump_png(path: &str) -> Result<(), String> {
    clock::init_locale();
    let fonts = Fonts::load(FONT_FAMILY).ok_or("cannot load font")?;
    let mut icons = Icons::new(ICON_DIRS.iter().map(PathBuf::from).collect());
    let clock = clock::now();
    let live_text = bartext::read();
    let text = if live_text.is_empty() { PREVIEW_TEXT } else { live_text.as_str() };
    let mut status = status::read();
    status.bluetooth = system_bus::read_bluetooth_once();
    let layout = ui::layout(PREVIEW_WIDTH, &fonts, &clock, &status, 0);
    let mut pixmap = Pixmap::new((PREVIEW_WIDTH * PREVIEW_SCALE) as u32, (BAR_HEIGHT as f32 * PREVIEW_SCALE) as u32)
        .ok_or("pixmap size")?;
    let mut painter = Painter { pixmap: &mut pixmap, fonts: &fonts, icons: &mut icons, scale: PREVIEW_SCALE };
    ui::paint(&mut painter, &layout, &Content { text, clock: &clock, status: &status, tray: &[] }, Some(ui::Target::Power));
    pixmap.save_png(path).map_err(|error| error.to_string())
}

pub fn dump_calendar_png(path: &str) -> Result<(), String> {
    clock::init_locale();
    let fonts = Fonts::load(FONT_FAMILY).ok_or("cannot load font")?;
    let mut icons = Icons::new(Vec::new());
    let today = calendar::today().ok_or("no local time")?;
    let mut pixmap = calendar_ui::new_pixmap(PREVIEW_SCALE).ok_or("pixmap size")?;
    let mut painter = Painter { pixmap: &mut pixmap, fonts: &fonts, icons: &mut icons, scale: PREVIEW_SCALE };
    calendar_ui::paint(&mut painter, today.month, Some(&today));
    pixmap.save_png(path).map_err(|error| error.to_string())
}
