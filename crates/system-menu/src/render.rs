//! Shared render resources (fonts, icon theme) and the offscreen `--dump` mode.

use crate::theme::{FONT_FAMILY, FONT_SIZE};
use crate::ui::{self, Model, Painter};
use crate::osd;
use crate::backends;
use gfx::{Fonts, Icons, Pixmap};
use std::path::PathBuf;

const ICON_THEME_DIRS: [&str; 5] = [
    "/usr/share/icons/Adwaita/symbolic/categories",
    "/usr/share/icons/Adwaita/symbolic/status",
    "/usr/share/icons/Adwaita/symbolic/devices",
    "/usr/share/icons/Adwaita/symbolic/actions",
    "/usr/share/icons/Adwaita/symbolic/ui",
];

pub fn load_fonts() -> Result<Fonts, String> {
    Fonts::load(FONT_FAMILY).ok_or_else(|| format!("cannot load font {FONT_FAMILY} ({FONT_SIZE}px)"))
}

pub fn load_icons() -> Icons {
    Icons::new(ICON_THEME_DIRS.iter().map(PathBuf::from).collect())
}

pub fn dump_png(path: &str, expand_output: bool) -> Result<(), String> {
    const DUMP_SCALE: f32 = 2.0;
    let fonts = load_fonts()?;
    let mut icons = load_icons();
    let mut model = Model::new();
    model.output_expanded = expand_output;
    let snapshot = backends::read_snapshot();
    model.slider_percent = if snapshot.volume.muted { 0.0 } else { snapshot.volume.percent as f32 };
    model.snapshot = Some(snapshot);
    let layout = ui::layout(&model, &fonts);
    let mut pixmap = Pixmap::new((layout.size.0 * DUMP_SCALE) as u32, (layout.size.1 * DUMP_SCALE) as u32)
        .ok_or("pixmap size")?;
    let mut painter = Painter { pixmap: &mut pixmap, fonts: &fonts, icons: &mut icons, scale: DUMP_SCALE };
    ui::paint(&mut painter, &model, &layout);
    pixmap.save_png(path).map_err(|error| error.to_string())
}

pub fn dump_osd_png(path: &str) -> Result<(), String> {
    const DUMP_SCALE: f32 = 2.0;
    let fonts = load_fonts()?;
    let mut icons = load_icons();
    let layout = osd::layout(&fonts);
    let mut pixmap = Pixmap::new((layout.size.0 * DUMP_SCALE) as u32, (layout.size.1 * DUMP_SCALE) as u32)
        .ok_or("pixmap size")?;
    let mut painter = Painter { pixmap: &mut pixmap, fonts: &fonts, icons: &mut icons, scale: DUMP_SCALE };
    osd::paint(&mut painter, &backends::read_volume(), &layout);
    pixmap.save_png(path).map_err(|error| error.to_string())
}
