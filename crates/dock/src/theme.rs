//! Design tokens carried over from the ironbar stylesheet (logical pixels).

use gfx::Color;
use gfx::draw::rgba;

pub const ICON_SIZE: u32 = 44;
pub const DOCK_RADIUS: f32 = 18.0;
pub const DOCK_PADDING_X: f32 = 10.0;
pub const DOCK_PADDING_TOP: f32 = 6.0;
pub const DOCK_PADDING_BOTTOM: f32 = 8.0;
pub const ITEM_PADDING_X: f32 = 6.0;
pub const ITEM_PADDING_TOP: f32 = 4.0;
pub const ITEM_PADDING_BOTTOM: f32 = 10.0;
pub const ITEM_MARGIN_X: f32 = 3.0;
pub const ITEM_RADIUS: f32 = 12.0;
pub const DOT_CENTER_Y_FRACTION: f32 = 0.92;
pub const DOT_RADIUS: f32 = 2.5;

pub const HOTSPOT_HEIGHT: u32 = 2;
pub const HOTSPOT_WIDTH_PERCENT: u32 = 60;
pub const FALLBACK_OUTPUT_WIDTH: u32 = 1920;

pub const HIDE_GRACE_MS: u64 = 600;
pub const REVEAL_SAFETY_MS: u64 = 2500;

pub const FONT_FAMILY: &str = "Adwaita Sans";
pub const FALLBACK_LETTER_SIZE: f32 = 22.0;

pub fn dock_background() -> Color {
    rgba(28, 28, 30, 0.82)
}
pub fn item_hover() -> Color {
    rgba(255, 255, 255, 0.07)
}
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
