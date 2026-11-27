//! Context menu popup above a dock item (pin / unpin): pure layout, painting, hit-testing.

use crate::theme::*;
use gfx::draw::{fill_rounded, stroke_rounded};
use gfx::{Area, Fonts, Pixmap, Weight};

pub struct Layout {
    pub size: (f32, f32),
    pub rows: Vec<Area>,
}

pub fn layout(fonts: &Fonts, labels: &[&str]) -> Layout {
    let widest = labels.iter().map(|label| fonts.measure(Weight::Regular, ROW_TEXT_SIZE, label)).fold(0.0, f32::max);
    let width = (widest + 2.0 * (LIST_PADDING + ROW_PADDING_X)).max(MENU_MIN_WIDTH).ceil();
    let rows = (0..labels.len())
        .map(|index| Area::new(LIST_PADDING, LIST_PADDING + index as f32 * ROW_HEIGHT, width - 2.0 * LIST_PADDING, ROW_HEIGHT))
        .collect();
    Layout { size: (width, 2.0 * LIST_PADDING + labels.len() as f32 * ROW_HEIGHT), rows }
}

pub fn hit_test(layout: &Layout, x: f32, y: f32) -> Option<usize> {
    layout.rows.iter().position(|row| row.contains(x, y))
}

pub fn paint(pm: &mut Pixmap, fonts: &Fonts, layout: &Layout, labels: &[&str], hover: Option<usize>, scale: f32) {
    pm.fill(tiny_skia::Color::TRANSPARENT);
    let whole = Area::new(0.0, 0.0, layout.size.0, layout.size.1).scaled(scale);
    fill_rounded(pm, whole, LIST_RADIUS * scale, dock_background());
    let border = LIST_BORDER_WIDTH * scale;
    stroke_rounded(pm, whole.inset(border / 2.0), LIST_RADIUS * scale, border, list_border());
    let px = ROW_TEXT_SIZE * scale;
    for (index, (area, label)) in layout.rows.iter().zip(labels).enumerate() {
        if hover == Some(index) {
            fill_rounded(pm, area.scaled(scale), ROW_RADIUS * scale, item_hover());
        }
        let top = area.center_y() * scale - fonts.line_height(Weight::Regular, px) / 2.0;
        fonts.draw(pm, Weight::Regular, px, (area.x + ROW_PADDING_X) * scale, top, text_focused(), label);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_are_hit_and_gaps_are_not() {
        let Some(fonts) = Fonts::load(FONT_FAMILY) else { return };
        let menu = layout(&fonts, &["Pin to dock", "Other"]);
        let second = menu.rows[1];
        assert_eq!(hit_test(&menu, second.center_x(), second.center_y()), Some(1));
        assert_eq!(hit_test(&menu, 0.0, 0.0), None);
    }
}
