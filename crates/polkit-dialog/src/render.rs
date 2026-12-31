//! Shared render resources and the offscreen `--dump` preview.

use crate::model::{Control, Key, Model, Request};
use crate::theme::{FONT_FAMILY, ICON_DIRS};
use crate::ui::{self, Painter};
use gfx::{Fonts, Icons, Pixmap};
use std::path::PathBuf;

const DUMP_SCALE: f32 = 2.0;

pub fn load_fonts() -> Result<Fonts, String> {
    Fonts::load(FONT_FAMILY).ok_or_else(|| format!("cannot load font {FONT_FAMILY}"))
}

pub fn load_icons() -> Icons {
    Icons::new(ICON_DIRS.iter().map(PathBuf::from).collect())
}

fn sample_model(sample: &str) -> Result<Model, String> {
    let own = Request {
        message: "Authentication is required to manage system services or other units.".to_owned(),
        user: "ada".to_owned(),
        is_own_account: true,
        ..Request::default()
    };
    let root = Request {
        message: "Authentication is needed to run `/usr/bin/pacman -S --needed rust labwc swaybg' as the super user".to_owned(),
        user: "root".to_owned(),
        ..Request::default()
    };
    let mut model = Model::new(if sample == "root" { root } else { own }, false);
    match sample {
        "root" => {}
        "prompt" => {
            model.key(Key::Text("secret"));
        }
        "checking" => {
            model.key(Key::Text("secret"));
            model.key(Key::Enter);
        }
        "error" => {
            model.fail(None);
            model.hover = Some(Control::Cancel);
        }
        _ => return Err(format!("unknown sample {sample}")),
    }
    Ok(model)
}

pub fn dump_png(sample: &str, path: &str) -> Result<(), String> {
    let model = sample_model(sample)?;
    let fonts = load_fonts()?;
    let mut icons = load_icons();
    let layout = ui::layout(&model, &fonts);
    let size = ((layout.size.0 * DUMP_SCALE) as u32, (layout.size.1 * DUMP_SCALE) as u32);
    let mut pixmap = Pixmap::new(size.0, size.1).ok_or("pixmap size")?;
    let mut painter = Painter { pixmap: &mut pixmap, fonts: &fonts, icons: &mut icons, scale: DUMP_SCALE };
    ui::paint(&mut painter, &model, &layout);
    pixmap.save_png(path).map_err(|error| error.to_string())
}
