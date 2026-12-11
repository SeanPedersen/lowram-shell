//! Offscreen rendering of any screen to a PNG for visual checks.

use crate::backdrop::Backdrop;
use crate::state::{Hit, Key, Model};
use crate::ui::{self, Assets};
use gfx::Pixmap;

const DUMP_SCALE: f32 = 2.0;
const DUMP_WIDTH: f32 = 960.0;
const DUMP_HEIGHT: f32 = 600.0;

/// Renders `model` after bringing it into the named state:
/// `shield`, `users`, `prompt`, `error`, `power` or `sessions`.
pub fn dump_png(mut model: Model, backdrop: &Backdrop, state: &str, path: &str) -> Result<(), String> {
    const SAMPLE_PASSWORD: &str = "password";
    match state {
        "shield" | "users" => {}
        "prompt" | "error" | "power" | "sessions" => {
            model.click((!model.users.is_empty()).then_some(Hit::User(0)));
            model.secret.push(SAMPLE_PASSWORD);
        }
        other => return Err(format!("unknown screen {other}")),
    }
    match state {
        "error" => {
            model.apply(crate::state::Reply::Denied(String::new()));
            model.caps_lock = true;
        }
        "power" => {
            model.click(Some(Hit::PowerButton));
            model.key(Key::Next);
        }
        "sessions" => {
            model.click(Some(Hit::SessionButton));
            model.key(Key::Next);
        }
        _ => {}
    }
    let mut assets = Assets::load()?;
    let mut pixmap = Pixmap::new((DUMP_WIDTH * DUMP_SCALE) as u32, (DUMP_HEIGHT * DUMP_SCALE) as u32).ok_or("pixmap size")?;
    let layout = ui::layout(&model, DUMP_WIDTH, DUMP_HEIGHT);
    ui::paint(&mut pixmap, &mut assets, backdrop, &model, &layout, DUMP_SCALE);
    pixmap.save_png(path).map_err(|error| error.to_string())
}
