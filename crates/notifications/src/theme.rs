//! Design tokens of the notification cards (logical pixels), matching the system-menu popover.

use gfx::Color;
use gfx::draw::rgba;

pub const FONT_FAMILY: &str = "Adwaita Sans";

pub const CARD_WIDTH: f32 = 360.0;
pub const CARD_RADIUS: f32 = 16.0;
pub const CARD_BORDER: f32 = 1.0;
pub const CRITICAL_BORDER: f32 = 1.5;
pub const CARD_PADDING: f32 = 14.0;
pub const CARD_GAP: f32 = 8.0;

pub const ICON_SIZE: f32 = 40.0;
pub const ICON_GAP: f32 = 12.0;
pub const IMAGE_RADIUS: f32 = 8.0;
/// Icons are decoded once at this size (covers output scale 2) and scaled down when painted.
pub const ICON_DECODE_PX: u32 = 80;

pub const APP_NAME_SIZE: f32 = 11.0;
pub const SUMMARY_SIZE: f32 = 13.5;
pub const BODY_SIZE: f32 = 13.0;
pub const HEADER_GAP: f32 = 2.0;
pub const BODY_GAP: f32 = 2.0;
pub const SUMMARY_MAX_LINES: usize = 2;
pub const BODY_MAX_LINES: usize = 4;

pub const CLOSE_SIZE: f32 = 22.0;
pub const CLOSE_INSET: f32 = 8.0;
pub const CLOSE_ICON_SIZE: f32 = 14.0;
pub const CLOSE_ICON: &str = "window-close-symbolic";
pub const SYMBOLIC_ICON_DIRS: [&str; 1] = ["/usr/share/icons/Adwaita/symbolic/ui"];

pub const ACTIONS_GAP: f32 = 12.0;
pub const ACTION_HEIGHT: f32 = 30.0;
pub const ACTION_SPACING: f32 = 6.0;
pub const ACTION_TEXT_SIZE: f32 = 12.5;
pub const MAX_ACTIONS: usize = 3;
pub const PILL_RADIUS: f32 = 99.0;

pub const FOOTER_HEIGHT: f32 = 36.0;
pub const FOOTER_PADDING: f32 = 6.0;
pub const FOOTER_TEXT_SIZE: f32 = 12.0;
pub const CLEAR_ALL_LABEL: &str = "Clear all";
pub const CLEAR_ALL_PADDING_X: f32 = 12.0;

pub const TOP_MARGIN: i32 = 6;
pub const RIGHT_MARGIN: i32 = 8;

pub fn card_background() -> Color {
    rgba(0x24, 0x24, 0x24, 1.0)
}
pub fn card_hover() -> Color {
    rgba(0x2c, 0x2c, 0x2c, 1.0)
}
pub fn card_border() -> Color {
    rgba(255, 255, 255, 0.08)
}
pub fn critical_border() -> Color {
    rgba(0xe0, 0x1b, 0x24, 1.0)
}
pub fn text() -> Color {
    rgba(255, 255, 255, 1.0)
}
pub fn text_secondary() -> Color {
    rgba(255, 255, 255, 0.78)
}
pub fn muted() -> Color {
    rgba(255, 255, 255, 0.55)
}
pub fn close_idle() -> Color {
    rgba(255, 255, 255, 0.45)
}
pub fn control_idle() -> Color {
    rgba(255, 255, 255, 0.09)
}
pub fn control_hover() -> Color {
    rgba(255, 255, 255, 0.16)
}
