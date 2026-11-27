//! Pure layout, painting and hit-testing of the month calendar popup.

use crate::calendar::{Month, Today, weekday_labels};
use crate::theme::*;
use crate::ui::Painter;
use gfx::draw::{Area, fill_rounded, stroke_rounded, with_alpha};
use gfx::{Pixmap, Weight};

const COLUMNS: usize = 7;
const MAX_WEEK_ROWS: usize = 6;
const PREVIOUS_ARROW: &str = "‹";
const NEXT_ARROW: &str = "›";

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Hit {
    Previous,
    Next,
    Title,
}

/// Fixed size for the tallest month so the popup never resizes while browsing.
pub fn size() -> (u32, u32) {
    let width = COLUMNS as f32 * CALENDAR_CELL_WIDTH + 2.0 * CALENDAR_PADDING;
    let height = CALENDAR_HEADER_HEIGHT + CALENDAR_WEEKDAY_HEIGHT + MAX_WEEK_ROWS as f32 * CALENDAR_CELL_HEIGHT + 2.0 * CALENDAR_PADDING;
    (width.ceil() as u32, height.ceil() as u32)
}

fn arrow_area(left: bool) -> Area {
    let width = size().0 as f32;
    let side = CALENDAR_HEADER_HEIGHT;
    let x = if left { CALENDAR_PADDING } else { width - CALENDAR_PADDING - side };
    Area::new(x, CALENDAR_PADDING / 2.0, side, side)
}

fn title_area() -> Area {
    let (previous, next) = (arrow_area(true), arrow_area(false));
    Area::new(previous.x + previous.w, previous.y, next.x - previous.x - previous.w, previous.h)
}

fn cell_area(row: usize, column: usize) -> Area {
    let top = CALENDAR_PADDING / 2.0 + CALENDAR_HEADER_HEIGHT + CALENDAR_WEEKDAY_HEIGHT;
    Area::new(
        CALENDAR_PADDING + column as f32 * CALENDAR_CELL_WIDTH,
        top + row as f32 * CALENDAR_CELL_HEIGHT,
        CALENDAR_CELL_WIDTH,
        CALENDAR_CELL_HEIGHT,
    )
}

pub fn hit_test(x: f32, y: f32) -> Option<Hit> {
    if arrow_area(true).contains(x, y) {
        return Some(Hit::Previous);
    }
    if arrow_area(false).contains(x, y) {
        return Some(Hit::Next);
    }
    title_area().contains(x, y).then_some(Hit::Title)
}

fn draw_centered(painter: &mut Painter, weight: Weight, size: f32, area: Area, color: gfx::Color, text: &str) {
    let scale = painter.scale;
    let fonts = painter.fonts;
    let width = fonts.measure(weight, size * scale, text);
    let top = area.center_y() * scale - fonts.line_height(weight, size * scale) / 2.0;
    fonts.draw(painter.pixmap, weight, size * scale, area.center_x() * scale - width / 2.0, top, color, text);
}

pub fn paint(painter: &mut Painter, month: Month, today: Option<&Today>) {
    let scale = painter.scale;
    let (width, height) = size();
    painter.pixmap.fill(gfx::Color::TRANSPARENT);
    let whole = Area::new(0.0, 0.0, width as f32, height as f32).scaled(scale);
    fill_rounded(painter.pixmap, whole, CALENDAR_RADIUS * scale, background());
    let border = CALENDAR_BORDER_WIDTH * scale;
    stroke_rounded(painter.pixmap, whole.inset(border / 2.0), CALENDAR_RADIUS * scale, border, calendar_border());

    draw_centered(painter, Weight::Bold, CALENDAR_TEXT_SIZE, title_area(), foreground(), &month.title());
    draw_centered(painter, Weight::Regular, CALENDAR_ARROW_SIZE, arrow_area(true), foreground(), PREVIOUS_ARROW);
    draw_centered(painter, Weight::Regular, CALENDAR_ARROW_SIZE, arrow_area(false), foreground(), NEXT_ARROW);

    let weekday_top = CALENDAR_PADDING / 2.0 + CALENDAR_HEADER_HEIGHT;
    for (column, label) in weekday_labels(month).iter().enumerate() {
        let cell = Area::new(cell_area(0, column).x, weekday_top, CALENDAR_CELL_WIDTH, CALENDAR_WEEKDAY_HEIGHT);
        draw_centered(painter, Weight::Regular, CALENDAR_TEXT_SIZE, cell, muted(), label);
    }

    let today_day = today.filter(|today| today.month == month).map(|today| today.day);
    for day in 1..=month.days() {
        let slot = month.first_weekday() + day as usize - 1;
        let cell = cell_area(slot / COLUMNS, slot % COLUMNS);
        let is_today = today_day == Some(day);
        if is_today {
            let diameter = CALENDAR_TODAY_RADIUS * 2.0;
            let highlight = Area::new(cell.center_x() - CALENDAR_TODAY_RADIUS, cell.center_y() - CALENDAR_TODAY_RADIUS, diameter, diameter);
            fill_rounded(painter.pixmap, highlight.scaled(scale), CALENDAR_TODAY_RADIUS * scale, accent());
        }
        let color = if is_today { on_accent() } else { with_alpha(foreground(), 0.92) };
        let weight = if is_today { Weight::Bold } else { Weight::Regular };
        draw_centered(painter, weight, CALENDAR_TEXT_SIZE, cell, color, &day.to_string());
    }
}

/// Offscreen render target for the preview.
pub fn new_pixmap(scale: f32) -> Option<Pixmap> {
    let (width, height) = size();
    Pixmap::new((width as f32 * scale) as u32, (height as f32 * scale) as u32)
}
