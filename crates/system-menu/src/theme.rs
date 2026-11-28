//! Design tokens carried over from the GTK stylesheet (logical pixels).

use gfx::Color;
use gfx::draw::rgba;

pub const CARD_WIDTH: f32 = 312.0;
pub const CARD_RADIUS: f32 = 18.0;
pub const CARD_BORDER: f32 = 1.0;
pub const CARD_PADDING: f32 = 12.0;
pub const SECTION_GAP: f32 = 8.0;
pub const ITEM_GAP: f32 = 6.0;
pub const PILL_RADIUS: f32 = 99.0;

pub const ROUND_BUTTON: f32 = 28.0;
pub const SLIDER_HEIGHT: f32 = 22.0;
pub const TILE_MIN_CONTENT_HEIGHT: f32 = 24.0;
pub const TILE_PADDING_X: f32 = 12.0;
pub const TILE_PADDING_Y: f32 = 5.0;
pub const TILE_ICON_GAP: f32 = 8.0;

pub const DEVICE_ROW_HEIGHT: f32 = 28.0;
pub const DEVICE_ROW_RADIUS: f32 = 14.0;
pub const DEVICE_LIST_GAP: f32 = 2.0;

pub const ICON_SIZE: f32 = 16.0;
pub const BATTERY_GAP: f32 = 6.0;

pub const FONT_FAMILY: &str = "Adwaita Sans";
pub const FONT_SIZE: f32 = 11.0 * 96.0 / 72.0;

pub const OSD_WIDTH: f32 = 280.0;
pub const OSD_HEIGHT: f32 = 52.0;
pub const OSD_PADDING: f32 = 18.0;
pub const OSD_GAP: f32 = 12.0;
pub const OSD_TROUGH_HEIGHT: f32 = 6.0;
pub const OSD_BOTTOM_MARGIN: i32 = 96;

pub const TOP_MARGIN: i32 = 6;
pub const RIGHT_MARGIN: i32 = 8;

pub fn card_background() -> Color {
    rgba(0x24, 0x24, 0x24, 1.0)
}
pub fn card_border() -> Color {
    rgba(255, 255, 255, 0.08)
}
pub fn text() -> Color {
    rgba(255, 255, 255, 1.0)
}
pub fn control_idle() -> Color {
    rgba(255, 255, 255, 0.09)
}
pub fn control_hover() -> Color {
    rgba(255, 255, 255, 0.15)
}
pub fn accent() -> Color {
    rgba(0x35, 0x84, 0xe4, 1.0)
}
pub fn accent_hover() -> Color {
    rgba(0x4a, 0x94, 0xea, 1.0)
}
pub fn destructive() -> Color {
    rgba(0xc0, 0x1c, 0x28, 1.0)
}
pub fn destructive_hover() -> Color {
    rgba(0xe0, 0x1b, 0x24, 1.0)
}
pub fn slider_fill() -> Color {
    rgba(255, 255, 255, 1.0)
}
