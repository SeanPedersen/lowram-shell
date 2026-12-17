//! Shared render resources (fonts, icon theme) and the offscreen `--dump` mode.

use crate::model::{Model, Page, Prompt, RowKind};
use crate::theme::{DEFAULT_HEIGHT, DEFAULT_WIDTH, FONT_FAMILY, FONT_SIZE};
use crate::ui::{self, Painter};
use crate::{autostart, bluetooth, power, wifi};
use gfx::{Fonts, Icons, Pixmap};
use std::path::PathBuf;

const ICON_THEME_DIRS: [&str; 7] = [
    "/usr/share/icons/Adwaita/symbolic/status",
    "/usr/share/icons/Adwaita/symbolic/devices",
    "/usr/share/icons/Adwaita/symbolic/actions",
    "/usr/share/icons/Adwaita/symbolic/ui",
    "/usr/share/icons/Adwaita/symbolic/categories",
    "/usr/share/icons/Adwaita/symbolic/mimetypes",
    "/usr/share/icons/Adwaita/symbolic/legacy",
];
const DUMP_SCALE: f32 = 2.0;

pub fn load_fonts() -> Result<Fonts, String> {
    Fonts::load(FONT_FAMILY).ok_or_else(|| format!("cannot load font {FONT_FAMILY} ({FONT_SIZE}px)"))
}

pub fn load_icons() -> Icons {
    Icons::new(ICON_THEME_DIRS.iter().map(PathBuf::from).collect())
}

/// Renders `page` with live system state; `prompt` opens the password prompt on the first
/// unsaved (else any) secured network, `Some(true)` with the password shown; `expand` opens
/// the details of the first connected row.
pub fn dump_png(page: Page, prompt: Option<bool>, expand: bool, path: &str) -> Result<(), String> {
    let fonts = load_fonts()?;
    let mut icons = load_icons();
    let mut model = Model::new(page);
    model.wifi = Some(wifi::read_state());
    model.bluetooth = Some(bluetooth::read_state());
    model.power = Some(power::read_state());
    model.set_autostart(autostart::read_state());
    if let Some(reveal) = prompt {
        let networks = model.wifi.as_ref().map(|wifi| wifi.networks.as_slice()).unwrap_or_default();
        let secured = networks.iter().find(|n| n.secured && !n.saved).or_else(|| networks.iter().find(|n| n.secured));
        model.prompt = secured.map(|network| Prompt { password: "hunter2".into(), show_password: reveal, ..Prompt::new(&network.ssid) });
    }
    if expand {
        model.expanded = model.rows().into_iter().find(|row| row.highlighted || row.kind == RowKind::Item).map(|row| row.key);
    }
    let size = (DEFAULT_WIDTH as f32, DEFAULT_HEIGHT as f32);
    let rows = model.rows();
    let layout = ui::layout(&model, &rows, size, &fonts);
    let mut pixmap = Pixmap::new((size.0 * DUMP_SCALE) as u32, (size.1 * DUMP_SCALE) as u32).ok_or("pixmap size")?;
    let mut painter = Painter { pixmap: &mut pixmap, fonts: &fonts, icons: &mut icons, scale: DUMP_SCALE };
    ui::paint(&mut painter, &model, &rows, &layout);
    pixmap.save_png(path).map_err(|error| error.to_string())
}
