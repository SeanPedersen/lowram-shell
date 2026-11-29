//! Design tokens carried over from the ironbar stylesheet (logical pixels).

use gfx::Color;
use gfx::draw::rgba;

/// Icon edge length in logical pixels (`icon-size` in the dock config); the dock scales with it.
pub fn icon_size() -> u32 {
    crate::config::icon_size()
}

pub const DEFAULT_ICON_SIZE: u32 = 52;
pub const DOCK_RADIUS: f32 = 20.0;
/// Space between the floating dock and the bottom screen edge.
pub const DOCK_FLOAT_GAP: f32 = 8.0;
pub const DOCK_BORDER_WIDTH: f32 = 1.0;
pub const DOCK_PADDING_X: f32 = 10.0;
pub const DOCK_PADDING_TOP: f32 = 5.0;
pub const DOCK_PADDING_BOTTOM: f32 = 3.0;
pub const ITEM_PADDING_X: f32 = 3.0;
pub const ITEM_PADDING_TOP: f32 = 2.0;
pub const ITEM_PADDING_BOTTOM: f32 = 10.0;
pub const ITEM_MARGIN_X: f32 = 3.0;
pub const ITEM_RADIUS: f32 = 12.0;
pub const DOT_CENTER_Y_FRACTION: f32 = 0.92;
pub const DOT_RADIUS: f32 = 2.5;

pub const HOTSPOT_HEIGHT: u32 = 2;
pub const HOTSPOT_WIDTH_PERCENT: u32 = 60;
pub const FALLBACK_OUTPUT_WIDTH: u32 = 1920;

/// Horizontal pointer travel before a press on a pinned item becomes a drag.
pub const DRAG_THRESHOLD_PX: f32 = 6.0;
pub const MENU_MIN_WIDTH: f32 = 170.0;

pub const HIDE_GRACE_MS: u64 = 600;
pub const REVEAL_SAFETY_MS: u64 = 2500;

pub const LIST_GAP_ABOVE_DOCK: f32 = 8.0;
pub const LIST_EDGE_MARGIN: f32 = 8.0;
pub const LIST_RADIUS: f32 = 14.0;
pub const LIST_PADDING: f32 = 6.0;
pub const LIST_MIN_WIDTH: f32 = 220.0;
pub const LIST_MAX_WIDTH: f32 = 340.0;
pub const LIST_HEADER_HEIGHT: f32 = 26.0;
pub const LIST_HEADER_TEXT_SIZE: f32 = 11.5;
pub const LIST_BORDER_WIDTH: f32 = 1.0;
pub const ROW_HEIGHT: f32 = 34.0;
pub const ROW_RADIUS: f32 = 9.0;
pub const ROW_PADDING_X: f32 = 8.0;
pub const ROW_ICON_SIZE: u32 = 20;
pub const ROW_ICON_GAP: f32 = 10.0;
pub const ROW_TEXT_SIZE: f32 = 13.0;
pub const CLOSE_BUTTON_SIZE: f32 = 22.0;
pub const CLOSE_BUTTON_INSET: f32 = 6.0;
pub const CLOSE_GLYPH_SIZE: f32 = 17.0;
pub const CLOSE_GLYPH: &str = "×";

/// Hover must rest on an item this long before its window list opens.
pub const LIST_OPEN_DELAY_MS: u64 = 280;
/// Grace period after the pointer left dock and list before the list closes.
pub const LIST_CLOSE_DELAY_MS: u64 = 350;

pub const FONT_FAMILY: &str = "Adwaita Sans";
pub const FALLBACK_LETTER_SIZE: f32 = 22.0;

pub fn dock_background() -> Color {
    rgba(28, 28, 30, 0.82)
}
/// Hairline that separates the floating dock from whatever is behind it.
pub fn dock_border() -> Color {
    rgba(255, 255, 255, 0.10)
}
pub fn item_hover() -> Color {
    rgba(255, 255, 255, 0.07)
}
/// Tile highlight at full press intensity (held button, start of the release fade).
pub fn item_press() -> Color {
    rgba(255, 255, 255, 0.20)
}
/// Time the press highlight takes to fade out after the button is released.
pub const PRESS_FADE_MS: u64 = 260;
/// Redraw cadence while the press highlight fades (~60 fps); no timer runs otherwise.
pub const PRESS_FADE_FRAME_MS: u64 = 16;
pub fn dot_open() -> Color {
    rgba(255, 255, 255, 0.60)
}
pub fn dot_focused() -> Color {
    rgba(255, 255, 255, 0.95)
}
pub fn fallback_tile() -> Color {
    rgba(255, 255, 255, 0.18)
}
pub fn fallback_letter() -> Color {
    rgba(255, 255, 255, 0.9)
}
pub fn list_border() -> Color {
    rgba(255, 255, 255, 0.10)
}
pub fn row_focused() -> Color {
    rgba(255, 255, 255, 0.10)
}
pub fn text_focused() -> Color {
    rgba(255, 255, 255, 0.96)
}
pub fn text_normal() -> Color {
    rgba(255, 255, 255, 0.74)
}
pub fn text_minimized() -> Color {
    rgba(255, 255, 255, 0.42)
}
pub fn text_header() -> Color {
    rgba(255, 255, 255, 0.50)
}
pub fn close_hover() -> Color {
    rgba(255, 255, 255, 0.18)
}
