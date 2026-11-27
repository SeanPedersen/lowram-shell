//! Volume on-screen display: pure layout and painting of the transient bottom pill.

use crate::backends::Volume;
use crate::theme::*;
use crate::ui::{Painter, volume_icon_name};
use gfx::draw::stroke_rounded;
use gfx::{Area, Fonts, Weight};

const MUTED_LABEL: &str = "Muted";
const WIDEST_PERCENT_LABEL: &str = "100%";

pub struct Layout {
    pub size: (f32, f32),
    icon_center_x: f32,
    trough: Area,
    label_right: f32,
}

pub fn layout(fonts: &Fonts) -> Layout {
    let label_width = [MUTED_LABEL, WIDEST_PERCENT_LABEL]
        .into_iter()
        .map(|label| fonts.measure(Weight::Bold, FONT_SIZE, label))
        .fold(0.0, f32::max);
    let icon_center_x = OSD_PADDING + ICON_SIZE / 2.0;
    let trough_x = OSD_PADDING + ICON_SIZE + OSD_GAP;
    let label_right = OSD_WIDTH - OSD_PADDING;
    let trough_width = label_right - label_width - OSD_GAP - trough_x;
    let trough = Area::new(trough_x, (OSD_HEIGHT - OSD_TROUGH_HEIGHT) / 2.0, trough_width, OSD_TROUGH_HEIGHT);
    Layout { size: (OSD_WIDTH, OSD_HEIGHT), icon_center_x, trough, label_right }
}

fn label_text(volume: &Volume) -> String {
    if volume.muted { MUTED_LABEL.to_owned() } else { format!("{}%", volume.percent) }
}

pub fn paint(p: &mut Painter, volume: &Volume, layout: &Layout) {
    p.pixmap.fill(tiny_skia::Color::TRANSPARENT);
    let card = Area::new(0.0, 0.0, layout.size.0, layout.size.1);
    p.shape(card, PILL_RADIUS, card_background());
    let border = card.inset(CARD_BORDER / 2.0).scaled(p.scale);
    stroke_rounded(p.pixmap, border, PILL_RADIUS * p.scale, CARD_BORDER * p.scale, card_border());

    let center_y = layout.size.1 / 2.0;
    p.icon(volume_icon_name(volume), layout.icon_center_x, center_y);

    let trough = layout.trough;
    p.shape(trough, PILL_RADIUS, control_idle());
    let fraction = if volume.muted { 0.0 } else { (volume.percent as f32 / 100.0).clamp(0.0, 1.0) };
    if fraction > 0.0 {
        let fill_width = (trough.w * fraction).max(trough.h);
        p.shape(Area::new(trough.x, trough.y, fill_width, trough.h), PILL_RADIUS, slider_fill());
    }

    let text_value = label_text(volume);
    let text_width = p.fonts.measure(Weight::Bold, FONT_SIZE, &text_value);
    let top = center_y - p.fonts.line_height(Weight::Bold, FONT_SIZE) / 2.0;
    p.label(Weight::Bold, FONT_SIZE, layout.label_right - text_width, top, text(), &text_value);
}
