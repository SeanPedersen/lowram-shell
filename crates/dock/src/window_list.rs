//! Window list popup above a dock item with several windows: pure layout, painting, hit-testing.
//!
//! One row per window (app icon, title, close button on hover); the focused window is highlighted,
//! minimized ones are dimmed. Renders to a `Pixmap`, no Wayland.

use crate::theme::*;
use gfx::draw::{fill_rounded, stroke_rounded};
use gfx::icons::blit;
use gfx::{Area, Fonts, Pixmap, Weight};

pub struct WindowRow<'a> {
    pub title: &'a str,
    pub focused: bool,
    pub minimized: bool,
}

pub struct ListView<'a> {
    pub app_name: &'a str,
    pub icon: Option<&'a Pixmap>,
    pub rows: &'a [WindowRow<'a>],
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Hit {
    Window(usize),
    Close(usize),
}

pub struct Layout {
    pub size: (f32, f32),
    pub rows: Vec<Area>,
}

pub fn layout(fonts: &Fonts, titles: &[&str]) -> Layout {
    let widest_title = titles.iter().map(|title| fonts.measure(Weight::Bold, ROW_TEXT_SIZE, title)).fold(0.0, f32::max);
    let chrome = 2.0 * (LIST_PADDING + ROW_PADDING_X) + ROW_ICON_SIZE as f32 + 2.0 * ROW_ICON_GAP + CLOSE_BUTTON_SIZE;
    let width = (widest_title + chrome).clamp(LIST_MIN_WIDTH, LIST_MAX_WIDTH).ceil();
    let rows = (0..titles.len())
        .map(|index| {
            let top = LIST_PADDING + LIST_HEADER_HEIGHT + index as f32 * ROW_HEIGHT;
            Area::new(LIST_PADDING, top, width - 2.0 * LIST_PADDING, ROW_HEIGHT)
        })
        .collect();
    let height = 2.0 * LIST_PADDING + LIST_HEADER_HEIGHT + titles.len() as f32 * ROW_HEIGHT;
    Layout { size: (width, height), rows }
}

fn close_button(row: Area) -> Area {
    let x = row.x + row.w - CLOSE_BUTTON_INSET - CLOSE_BUTTON_SIZE;
    Area::new(x, row.center_y() - CLOSE_BUTTON_SIZE / 2.0, CLOSE_BUTTON_SIZE, CLOSE_BUTTON_SIZE)
}

pub fn hit_test(layout: &Layout, x: f32, y: f32) -> Option<Hit> {
    let index = layout.rows.iter().position(|row| row.contains(x, y))?;
    if close_button(layout.rows[index]).contains(x, y) {
        return Some(Hit::Close(index));
    }
    Some(Hit::Window(index))
}

fn row_index(hit: Hit) -> usize {
    match hit {
        Hit::Window(index) | Hit::Close(index) => index,
    }
}

fn centered_text_top(fonts: &Fonts, weight: Weight, px: f32, center_y: f32) -> f32 {
    center_y - fonts.line_height(weight, px) / 2.0
}

fn paint_header(pm: &mut Pixmap, fonts: &Fonts, layout: &Layout, view: &ListView, scale: f32) {
    let count = view.rows.len();
    let text = format!("{} · {count} windows", view.app_name);
    let px = LIST_HEADER_TEXT_SIZE * scale;
    let max_width = (layout.size.0 - 2.0 * (LIST_PADDING + ROW_PADDING_X)) * scale;
    let text = fonts.ellipsize(Weight::Bold, px, &text, max_width);
    let center_y = (LIST_PADDING + LIST_HEADER_HEIGHT / 2.0) * scale;
    let x = (LIST_PADDING + ROW_PADDING_X) * scale;
    fonts.draw(pm, Weight::Bold, px, x, centered_text_top(fonts, Weight::Bold, px, center_y), text_header(), &text);
}

fn paint_row(pm: &mut Pixmap, fonts: &Fonts, area: Area, row: &WindowRow, icon: Option<&Pixmap>, hover: Option<Hit>, index: usize, scale: f32) {
    let hovered = hover.map(row_index) == Some(index);
    if row.focused {
        fill_rounded(pm, area.scaled(scale), ROW_RADIUS * scale, row_focused());
    }
    if hovered {
        fill_rounded(pm, area.scaled(scale), ROW_RADIUS * scale, item_hover());
    }
    let icon_x = area.x + ROW_PADDING_X;
    if let Some(icon) = icon {
        let top = area.center_y() - ROW_ICON_SIZE as f32 / 2.0;
        blit(pm, icon, (icon_x * scale).round() as i32, (top * scale).round() as i32);
    }
    let text_x = icon_x + ROW_ICON_SIZE as f32 + ROW_ICON_GAP;
    let text_right = close_button(area).x - ROW_ICON_GAP / 2.0;
    let weight = if row.focused { Weight::Bold } else { Weight::Regular };
    let color = match (row.focused, row.minimized) {
        (true, _) => text_focused(),
        (false, true) => text_minimized(),
        (false, false) => text_normal(),
    };
    let px = ROW_TEXT_SIZE * scale;
    let title = fonts.ellipsize(weight, px, row.title, (text_right - text_x) * scale);
    let top = centered_text_top(fonts, weight, px, area.center_y() * scale);
    fonts.draw(pm, weight, px, text_x * scale, top, color, &title);
    if !hovered {
        return;
    }
    let button = close_button(area);
    if hover == Some(Hit::Close(index)) {
        fill_rounded(pm, button.scaled(scale), CLOSE_BUTTON_SIZE / 2.0 * scale, close_hover());
    }
    let glyph_px = CLOSE_GLYPH_SIZE * scale;
    let glyph_x = button.center_x() * scale - fonts.measure(Weight::Regular, glyph_px, CLOSE_GLYPH) / 2.0;
    let glyph_top = centered_text_top(fonts, Weight::Regular, glyph_px, button.center_y() * scale);
    fonts.draw(pm, Weight::Regular, glyph_px, glyph_x, glyph_top, text_focused(), CLOSE_GLYPH);
}

pub fn paint(pm: &mut Pixmap, fonts: &Fonts, layout: &Layout, view: &ListView, hover: Option<Hit>, scale: f32) {
    pm.fill(tiny_skia::Color::TRANSPARENT);
    let whole = Area::new(0.0, 0.0, layout.size.0, layout.size.1).scaled(scale);
    fill_rounded(pm, whole, LIST_RADIUS * scale, dock_background());
    let border = LIST_BORDER_WIDTH * scale;
    stroke_rounded(pm, whole.inset(border / 2.0), LIST_RADIUS * scale, border, list_border());
    paint_header(pm, fonts, layout, view, scale);
    for (index, (area, row)) in layout.rows.iter().zip(view.rows).enumerate() {
        paint_row(pm, fonts, *area, row, view.icon, hover, index, scale);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_stack_below_header_and_size_grows() {
        let fonts = Fonts::load(FONT_FAMILY);
        let Some(fonts) = fonts else { return };
        let two = layout(&fonts, &["a", "b"]);
        let three = layout(&fonts, &["a", "b", "c"]);
        assert!(three.size.1 > two.size.1);
        assert!(two.rows[0].y >= LIST_PADDING + LIST_HEADER_HEIGHT);
    }

    #[test]
    fn close_button_wins_over_row_on_its_area() {
        let Some(fonts) = Fonts::load(FONT_FAMILY) else { return };
        let list = layout(&fonts, &["a", "b"]);
        let button = close_button(list.rows[1]);
        assert_eq!(hit_test(&list, button.center_x(), button.center_y()), Some(Hit::Close(1)));
        let row = list.rows[1];
        assert_eq!(hit_test(&list, row.x + 2.0, row.center_y()), Some(Hit::Window(1)));
        assert_eq!(hit_test(&list, 0.0, 0.0), None);
    }
}
