//! Dock layout, hit-testing and painting. Pure of Wayland: renders to a `Pixmap`.

use crate::theme::*;
use gfx::draw::{fill_rounded, stroke_rounded, with_alpha};
use gfx::icons::blit;
use gfx::{Area, Fonts, Pixmap, Weight};

pub struct ItemView<'a> {
    pub label: &'a str,
    pub icon: Option<&'a Pixmap>,
    pub running: bool,
    pub focused: bool,
}

pub struct Layout {
    pub size: (f32, f32),
    pub items: Vec<Area>,
}

fn item_size() -> (f32, f32) {
    let width = ITEM_PADDING_X * 2.0 + icon_size() as f32;
    let height = ITEM_PADDING_TOP + icon_size() as f32 + ITEM_PADDING_BOTTOM;
    (width, height)
}

fn item_pitch() -> f32 {
    item_size().0 + 2.0 * ITEM_MARGIN_X
}

/// Slot under horizontal position `x`, clamped to `0..slot_count` (used while dragging).
pub fn slot_at(x: f32, slot_count: usize) -> usize {
    let raw = ((x - DOCK_PADDING_X) / item_pitch()).floor();
    raw.clamp(0.0, slot_count.saturating_sub(1) as f32) as usize
}

pub fn layout(item_count: usize) -> Layout {
    let (item_w, item_h) = item_size();
    let pitch = item_pitch();
    let items = (0..item_count)
        .map(|index| Area::new(DOCK_PADDING_X + ITEM_MARGIN_X + index as f32 * pitch, DOCK_PADDING_TOP, item_w, item_h))
        .collect();
    let width = 2.0 * DOCK_PADDING_X + item_count as f32 * pitch;
    Layout { size: (width.max(1.0), DOCK_PADDING_TOP + item_h + DOCK_PADDING_BOTTOM), items }
}

impl Layout {
    pub fn hit_test(&self, x: f32, y: f32) -> Option<usize> {
        self.items.iter().position(|area| area.contains(x, y))
    }
}

fn paint_fallback_icon(pm: &mut Pixmap, fonts: &Fonts, label: &str, area: Area, scale: f32) {
    let tile = Area::new(area.x + ITEM_PADDING_X, area.y + ITEM_PADDING_TOP, icon_size() as f32, icon_size() as f32);
    fill_rounded(pm, tile.scaled(scale), 10.0 * scale, fallback_tile());
    let Some(letter) = label.chars().next() else { return };
    let letter = letter.to_uppercase().to_string();
    let px = FALLBACK_LETTER_SIZE * scale;
    let width = fonts.measure(Weight::Bold, px, &letter);
    let top = tile.center_y() * scale - fonts.line_height(Weight::Bold, px) / 2.0;
    fonts.draw(pm, Weight::Bold, px, tile.center_x() * scale - width / 2.0, top, fallback_letter(), &letter);
}

/// Press highlight strength in 0..=1: full while held, then an ease-out fade over `PRESS_FADE_MS`.
pub fn press_intensity(ms_since_release: u64) -> f32 {
    let remaining = 1.0 - (ms_since_release as f32 / PRESS_FADE_MS as f32).min(1.0);
    remaining * remaining
}

/// `press` = (item index, intensity in 0..=1) of the tile showing the click highlight.
pub fn paint(
    pm: &mut Pixmap,
    fonts: &Fonts,
    layout: &Layout,
    views: &[ItemView],
    hover: Option<usize>,
    press: Option<(usize, f32)>,
    scale: f32,
) {
    pm.fill(tiny_skia::Color::TRANSPARENT);
    let body = Area::new(0.0, 0.0, layout.size.0, layout.size.1).scaled(scale);
    fill_rounded(pm, body, DOCK_RADIUS * scale, dock_background());
    let border = DOCK_BORDER_WIDTH * scale;
    stroke_rounded(pm, body.inset(border / 2.0), DOCK_RADIUS * scale, border, dock_border());

    for (index, (area, view)) in layout.items.iter().zip(views).enumerate() {
        if hover == Some(index) {
            fill_rounded(pm, area.scaled(scale), ITEM_RADIUS * scale, item_hover());
        }
        if let Some((_, intensity)) = press.filter(|(pressed, _)| *pressed == index) {
            let color = item_press();
            fill_rounded(pm, area.scaled(scale), ITEM_RADIUS * scale, with_alpha(color, color.alpha() * intensity));
        }
        match view.icon {
            Some(icon) => {
                let x = ((area.x + ITEM_PADDING_X) * scale).round() as i32;
                let y = ((area.y + ITEM_PADDING_TOP) * scale).round() as i32;
                blit(pm, icon, x, y);
            }
            None => paint_fallback_icon(pm, fonts, view.label, *area, scale),
        }
        if !view.running {
            continue;
        }
        let dot_color = if view.focused { dot_focused() } else { dot_open() };
        let center_y = area.y + area.h * DOT_CENTER_Y_FRACTION;
        let dot = Area::new(area.center_x() - DOT_RADIUS, center_y - DOT_RADIUS, DOT_RADIUS * 2.0, DOT_RADIUS * 2.0);
        fill_rounded(pm, dot.scaled(scale), DOT_RADIUS * scale, with_alpha(dot_color, dot_color.alpha()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_width_grows_with_item_count() {
        let (one, three) = (layout(1), layout(3));
        assert!(three.size.0 > one.size.0);
        assert_eq!(three.items.len(), 3);
    }

    #[test]
    fn press_intensity_fades_from_full_to_zero() {
        assert_eq!(press_intensity(0), 1.0);
        assert!(press_intensity(PRESS_FADE_MS / 2) < 0.5);
        assert_eq!(press_intensity(PRESS_FADE_MS * 2), 0.0);
    }

    #[test]
    fn slot_at_clamps_to_range() {
        let dock = layout(3);
        assert_eq!(slot_at(-50.0, 3), 0);
        assert_eq!(slot_at(dock.items[1].center_x(), 3), 1);
        assert_eq!(slot_at(10_000.0, 3), 2);
    }

    #[test]
    fn hit_test_finds_item_under_pointer() {
        let dock = layout(2);
        let second = dock.items[1];
        assert_eq!(dock.hit_test(second.center_x(), second.center_y()), Some(1));
        assert_eq!(dock.hit_test(0.0, 0.0), None);
    }
}
