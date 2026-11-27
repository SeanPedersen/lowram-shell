//! Pure layout, painting and hit-testing of a tray context-menu popup.

use crate::theme::*;
use crate::tray::MenuEntry;
use crate::ui::Painter;
use gfx::draw::{Area, fill_rounded, stroke_rounded, with_alpha};
use gfx::{Color, Fonts, Weight};

const SEPARATOR_LINE_HEIGHT: f32 = 1.0;
const SUBMENU_MARKER: &str = "›";

pub struct MenuLayout {
    pub size: (u32, u32),
    /// One row area per entry, in logical pixels.
    pub rows: Vec<Area>,
}

pub fn layout(fonts: &Fonts, entries: &[MenuEntry]) -> MenuLayout {
    let widest_label = entries
        .iter()
        .map(|entry| fonts.measure(Weight::Regular, MENU_TEXT_SIZE, &entry.label) + entry.depth as f32 * MENU_INDENT)
        .fold(0.0, f32::max);
    let width = (widest_label + 2.0 * MENU_ROW_PADDING_X + 2.0 * MENU_PADDING + MENU_INDENT).max(MENU_MIN_WIDTH);
    let mut top = MENU_PADDING;
    let rows = entries
        .iter()
        .map(|entry| {
            let height = if entry.separator { MENU_SEPARATOR_HEIGHT } else { MENU_ROW_HEIGHT };
            let area = Area::new(MENU_PADDING, top, width - 2.0 * MENU_PADDING, height);
            top += height;
            area
        })
        .collect();
    MenuLayout { size: (width.ceil() as u32, (top + MENU_PADDING).ceil() as u32), rows }
}

/// Index of the clickable entry under the point.
pub fn hit_test(layout: &MenuLayout, entries: &[MenuEntry], x: f32, y: f32) -> Option<usize> {
    let index = layout.rows.iter().position(|row| row.contains(x, y))?;
    entries.get(index).filter(|entry| entry.enabled && !entry.submenu).map(|_| index)
}

fn text_top(fonts: &Fonts, area: Area, scale: f32) -> f32 {
    area.center_y() * scale - fonts.line_height(Weight::Regular, MENU_TEXT_SIZE * scale) / 2.0
}

pub fn paint(painter: &mut Painter, layout: &MenuLayout, entries: &[MenuEntry], hover: Option<usize>) {
    let scale = painter.scale;
    painter.pixmap.fill(Color::TRANSPARENT);
    let whole = Area::new(0.0, 0.0, layout.size.0 as f32, layout.size.1 as f32).scaled(scale);
    fill_rounded(painter.pixmap, whole, MENU_RADIUS * scale, background());
    let border = CALENDAR_BORDER_WIDTH * scale;
    stroke_rounded(painter.pixmap, whole.inset(border / 2.0), MENU_RADIUS * scale, border, calendar_border());

    for (index, (entry, row)) in entries.iter().zip(&layout.rows).enumerate() {
        let scaled_row = row.scaled(scale);
        if entry.separator {
            let line = Area::new(scaled_row.x, scaled_row.center_y(), scaled_row.w, SEPARATOR_LINE_HEIGHT * scale);
            fill_rounded(painter.pixmap, line, 0.0, with_alpha(foreground(), 0.15));
            continue;
        }
        if hover == Some(index) {
            fill_rounded(painter.pixmap, scaled_row, MENU_ROW_RADIUS * scale, button_hover());
        }
        let color = if entry.enabled { foreground() } else { disabled() };
        let x = (row.x + MENU_ROW_PADDING_X + entry.depth as f32 * MENU_INDENT) * scale;
        painter.fonts.draw(painter.pixmap, Weight::Regular, MENU_TEXT_SIZE * scale, x, text_top(painter.fonts, *row, scale), color, &entry.label);
        if entry.submenu {
            let marker_x = (row.x + row.w - MENU_ROW_PADDING_X) * scale - painter.fonts.measure(Weight::Regular, MENU_TEXT_SIZE * scale, SUBMENU_MARKER);
            painter.fonts.draw(painter.pixmap, Weight::Regular, MENU_TEXT_SIZE * scale, marker_x, text_top(painter.fonts, *row, scale), disabled(), SUBMENU_MARKER);
        }
    }
}
