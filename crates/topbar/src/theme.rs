//! Design tokens of the top bar (logical pixels).

use gfx::Color;
use gfx::draw::rgba;

pub const BAR_HEIGHT: u32 = 32;
pub const FONT_FAMILY: &str = "Adwaita Sans";

pub const TEXT_SIZE: f32 = 16.0;
pub const CLOCK_SIZE: f32 = 18.0;
pub const TEXT_LEFT_PADDING: f32 = 20.0;
pub const TEXT_CLOCK_MARGIN: f32 = 24.0;
pub const CLOCK_PART_GAP: f32 = 12.0;

pub const POWER_BUTTON_SIZE: f32 = 28.0;
pub const POWER_BUTTON_RIGHT_MARGIN: f32 = 8.0;
pub const POWER_BUTTON_RADIUS: f32 = 8.0;
pub const POWER_BUTTON_PADDING_X: f32 = 8.0;
pub const POWER_ITEM_GAP: f32 = 10.0;
pub const STATUS_ICON_GAP: f32 = 4.0;
pub const STATUS_ICON_SIZE: u32 = 16;
pub const STATUS_TEXT_SIZE: f32 = 14.0;
pub const POWER_ICON_SIZE: u32 = 16;
pub const POWER_ICON_NAME: &str = "system-shutdown-symbolic";
pub const ICON_DIRS: [&str; 2] = [
    "/usr/share/icons/Adwaita/symbolic/actions",
    "/usr/share/icons/Adwaita/symbolic/status",
];
pub const POWER_MENU_COMMAND: &str = "system-menu";

pub fn background() -> Color {
    rgba(28, 28, 30, 0.92)
}
pub fn foreground() -> Color {
    rgba(255, 255, 255, 0.92)
}
pub fn muted() -> Color {
    rgba(255, 255, 255, 0.70)
}
pub fn bluetooth_idle() -> Color {
    rgba(255, 255, 255, 0.45)
}
pub fn button_hover() -> Color {
    rgba(255, 255, 255, 0.10)
}

pub const CLOCK_HOVER_PADDING_X: f32 = 10.0;
pub const CLOCK_HOVER_RADIUS: f32 = 8.0;

pub const POPUP_MARGIN_TOP: i32 = 6;
pub const CALENDAR_PADDING: f32 = 14.0;
pub const CALENDAR_CELL_WIDTH: f32 = 36.0;
pub const CALENDAR_CELL_HEIGHT: f32 = 32.0;
pub const CALENDAR_HEADER_HEIGHT: f32 = 40.0;
pub const CALENDAR_WEEKDAY_HEIGHT: f32 = 26.0;
pub const CALENDAR_RADIUS: f32 = 16.0;
pub const CALENDAR_BORDER_WIDTH: f32 = 1.0;
pub const CALENDAR_TEXT_SIZE: f32 = 15.0;
pub const CALENDAR_ARROW_SIZE: f32 = 20.0;
pub const CALENDAR_TODAY_RADIUS: f32 = 14.0;
pub const POPUP_CLOSE_GRACE_MS: u64 = 500;

pub fn calendar_border() -> Color {
    rgba(255, 255, 255, 0.10)
}
pub fn accent() -> Color {
    rgba(10, 132, 255, 1.0)
}
pub fn on_accent() -> Color {
    rgba(255, 255, 255, 1.0)
}

pub const TRAY_SLOT_SIZE: f32 = 28.0;
pub const TRAY_SLOT_GAP: f32 = 2.0;
pub const TRAY_ICON_SIZE: u32 = 18;
pub const TRAY_SLOT_RADIUS: f32 = 8.0;

pub const MENU_PADDING: f32 = 6.0;
pub const MENU_ROW_HEIGHT: f32 = 28.0;
pub const MENU_SEPARATOR_HEIGHT: f32 = 9.0;
pub const MENU_ROW_PADDING_X: f32 = 10.0;
pub const MENU_INDENT: f32 = 14.0;
pub const MENU_MIN_WIDTH: f32 = 180.0;
pub const MENU_RADIUS: f32 = 12.0;
pub const MENU_ROW_RADIUS: f32 = 7.0;
pub const MENU_TEXT_SIZE: f32 = 15.0;
pub const MENU_EDGE_MARGIN: f32 = 4.0;

pub fn disabled() -> Color {
    rgba(255, 255, 255, 0.35)
}
