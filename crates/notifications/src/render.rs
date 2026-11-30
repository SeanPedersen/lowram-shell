//! Shared render resources (fonts, close icon) and the offscreen `--dump` preview.

use crate::icon;
use crate::model::{Action, Notification, Stack, Urgency};
use crate::theme::{FONT_FAMILY, SYMBOLIC_ICON_DIRS};
use crate::ui::{self, Hit, Painter};
use gfx::{Fonts, Icons, Pixmap};
use std::path::PathBuf;

const DUMP_SCALE: f32 = 2.0;

pub fn load_fonts() -> Result<Fonts, String> {
    Fonts::load(FONT_FAMILY).ok_or_else(|| format!("cannot load font {FONT_FAMILY}"))
}

pub fn load_icons() -> Icons {
    Icons::new(SYMBOLIC_ICON_DIRS.iter().map(PathBuf::from).collect())
}

fn sample(id: u32, app: &str, icon_name: &str, summary: &str, body: &str, actions: &[(&str, &str)], urgency: Urgency) -> Notification {
    let actions = actions.iter().map(|(key, label)| Action { key: (*key).to_owned(), label: (*label).to_owned() }).collect();
    let icon = icon::from_reference(icon_name, false);
    Notification::new(id, app.to_owned(), summary.to_owned(), body.to_owned(), actions, urgency, false, icon, -1)
}

/// Sample stack (oldest pushed first) covering actions, long bodies, critical urgency and the footer.
fn sample_stack() -> Stack {
    let mut stack = Stack::default();
    let samples = [
        sample(1, "Spotify", "spotify", "Now playing", "Boards of Canada — Roygbiv", &[], Urgency::Low),
        sample(2, "Battery", "battery-caution-symbolic", "Battery low", "8% remaining. Plug in your charger soon.", &[], Urgency::Critical),
        sample(
            3,
            "Thunderbird",
            "thunderbird",
            "Anna Schmidt: Re: Release planning for the next sprint",
            "Sounds good! I moved the review to Thursday afternoon so we have time to test the new notification daemon on all machines before shipping it.",
            &[("default", "Open"), ("archive", "Archive"), ("reply", "Reply")],
            Urgency::Normal,
        ),
        sample(4, "Firefox", "firefox", "Download complete", "lowram-shell-main.tar.gz", &[("default", "Open")], Urgency::Normal),
        sample(5, "Telegram", "telegram", "Max", "Are we still on for lunch?", &[], Urgency::Normal),
    ];
    for notification in samples {
        stack.upsert(notification);
    }
    stack
}

/// Renders the sample stack at 2x, the newest card hovered (close button highlighted).
pub fn dump_png(path: &str) -> Result<(), String> {
    let fonts = load_fonts()?;
    let mut icons = load_icons();
    let stack = sample_stack();
    let layout = ui::layout(&stack, &fonts);
    let hover = layout.cards.first().map(|card| Hit::Close(card.id));
    let size = ((layout.size.0 * DUMP_SCALE) as u32, (layout.size.1 * DUMP_SCALE) as u32);
    let mut pixmap = Pixmap::new(size.0, size.1).ok_or("pixmap size")?;
    let mut painter = Painter { pixmap: &mut pixmap, fonts: &fonts, icons: &mut icons, scale: DUMP_SCALE };
    ui::paint(&mut painter, &stack, &layout, hover);
    pixmap.save_png(path).map_err(|error| error.to_string())
}
