//! Design tokens following the GNOME login and lock screens (logical pixels).

use gfx::Color;
use gfx::draw::rgba;

pub const FONT_FAMILY: &str = "Adwaita Sans";
pub const TEXT_SIZE: f32 = 15.0;
pub const SMALL_TEXT_SIZE: f32 = 13.0;
pub const NAME_SIZE: f32 = 24.0;
pub const SHIELD_TIME_SIZE: f32 = 84.0;
pub const SHIELD_DATE_SIZE: f32 = 22.0;

pub const TOP_BAR_HEIGHT: f32 = 32.0;
pub const EDGE_MARGIN: f32 = 16.0;
pub const ICON_SIZE: f32 = 16.0;
pub const ROUND_BUTTON: f32 = 40.0;
pub const BAR_BUTTON_WIDTH: f32 = 40.0;
pub const BAR_BUTTON_HEIGHT: f32 = 26.0;

pub const AVATAR_LARGE: f32 = 128.0;
pub const AVATAR_SMALL: f32 = 48.0;
pub const ENTRY_WIDTH: f32 = 300.0;
pub const ENTRY_HEIGHT: f32 = 40.0;
pub const ENTRY_RADIUS: f32 = 12.0;
pub const ENTRY_PADDING: f32 = 14.0;
pub const GAP: f32 = 12.0;
pub const BLOCK_GAP: f32 = 24.0;

pub const USER_ROW_WIDTH: f32 = 360.0;
pub const USER_ROW_HEIGHT: f32 = 72.0;
pub const USER_ROW_RADIUS: f32 = 16.0;

pub const MENU_WIDTH: f32 = 240.0;
pub const MENU_ROW_HEIGHT: f32 = 34.0;
pub const MENU_PADDING: f32 = 6.0;
pub const MENU_RADIUS: f32 = 14.0;
pub const MENU_ROW_RADIUS: f32 = 9.0;
pub const PILL_RADIUS: f32 = 99.0;
pub const FOCUS_BORDER: f32 = 2.0;

pub const CARET_WIDTH: f32 = 1.5;
pub const PASSWORD_DOT: f32 = 7.0;
pub const PASSWORD_DOT_GAP: f32 = 4.0;

pub fn greeter_background() -> Color {
    rgba(0x22, 0x22, 0x26, 1.0)
}
pub fn text() -> Color {
    rgba(255, 255, 255, 1.0)
}
pub fn dim_text() -> Color {
    rgba(255, 255, 255, 0.65)
}
pub fn error_text() -> Color {
    rgba(0xff, 0x93, 0x8c, 1.0)
}
pub fn control_idle() -> Color {
    rgba(255, 255, 255, 0.10)
}
pub fn control_hover() -> Color {
    rgba(255, 255, 255, 0.18)
}
pub fn accent() -> Color {
    rgba(0x35, 0x84, 0xe4, 1.0)
}
pub fn menu_background() -> Color {
    rgba(0x36, 0x36, 0x3a, 1.0)
}
