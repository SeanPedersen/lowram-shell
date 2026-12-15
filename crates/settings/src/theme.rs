//! Design tokens (logical pixels), matching the system-menu palette.

use gfx::Color;
use gfx::draw::rgba;

pub const DEFAULT_WIDTH: u32 = 760;
pub const DEFAULT_HEIGHT: u32 = 560;
pub const MIN_WIDTH: u32 = 560;
pub const MIN_HEIGHT: u32 = 360;

pub const SIDEBAR_WIDTH: f32 = 200.0;
pub const SIDEBAR_PADDING: f32 = 12.0;
pub const SIDEBAR_ITEM_HEIGHT: f32 = 40.0;
pub const SIDEBAR_ITEM_GAP: f32 = 4.0;
pub const CONTENT_PADDING: f32 = 24.0;
pub const HEADER_HEIGHT: f32 = 72.0;
pub const FOOTER_HEIGHT: f32 = 36.0;

pub const ROW_HEIGHT: f32 = 56.0;
pub const ROW_GAP: f32 = 6.0;
pub const ROW_RADIUS: f32 = 14.0;
pub const ROW_PADDING_X: f32 = 16.0;
pub const SECTION_HEIGHT: f32 = 38.0;
pub const PROMPT_HEIGHT: f32 = 56.0;
pub const PROMPT_FIELD_PADDING_X: f32 = 14.0;
/// Gap between the eye toggle and the field edge.
pub const PROMPT_REVEAL_INSET: f32 = 3.0;
pub const PROMPT_REVEAL_GAP: f32 = 6.0;
pub const PROMPT_HINT_OPACITY: f32 = 0.4;

pub const INFO_BUTTON: f32 = 28.0;
pub const DETAIL_LINE_HEIGHT: f32 = 26.0;
pub const DETAILS_PADDING_Y: f32 = 8.0;
pub const DETAILS_LABEL_GAP: f32 = 16.0;
pub const SEPARATOR_THICKNESS: f32 = 1.0;
pub const SEPARATOR_OPACITY: f32 = 0.1;

pub const BUTTON_HEIGHT: f32 = 32.0;
pub const BUTTON_PADDING_X: f32 = 14.0;
pub const BUTTON_GAP: f32 = 8.0;
pub const ICON_BUTTON: f32 = 36.0;
pub const PILL_RADIUS: f32 = 99.0;

pub const ICON_SIZE: f32 = 18.0;
pub const DETAIL_ICON_SIZE: f32 = 12.0;
pub const DETAIL_ICON_GAP: f32 = 4.0;
pub const ICON_TEXT_GAP: f32 = 14.0;

pub const SWITCH_WIDTH: f32 = 48.0;
pub const SWITCH_HEIGHT: f32 = 26.0;
pub const SWITCH_KNOB_INSET: f32 = 3.0;

pub const FONT_FAMILY: &str = "Adwaita Sans";
pub const FONT_SIZE: f32 = 11.0 * 96.0 / 72.0;
pub const TITLE_FONT_SCALE: f32 = 1.55;
pub const DETAIL_FONT_SCALE: f32 = 0.85;
pub const BUTTON_FONT_SCALE: f32 = 0.95;
pub const DETAIL_OPACITY: f32 = 0.7;
pub const CARET_WIDTH: f32 = 1.5;
pub const COPY_LABEL: &str = "Copy";
pub const COPY_PADDING_X: f32 = 8.0;
pub const PASSWORD_LABEL: &str = "Password";
pub const PASSWORD_DOT: char = '•';

pub fn window_background() -> Color {
    rgba(0x24, 0x24, 0x24, 1.0)
}
pub fn sidebar_background() -> Color {
    rgba(0x1c, 0x1c, 0x1c, 1.0)
}
pub fn text() -> Color {
    rgba(255, 255, 255, 1.0)
}
pub fn control_idle() -> Color {
    rgba(255, 255, 255, 0.07)
}
pub fn control_hover() -> Color {
    rgba(255, 255, 255, 0.13)
}
pub fn control_pressed() -> Color {
    rgba(255, 255, 255, 0.19)
}
pub fn accent() -> Color {
    rgba(0x35, 0x84, 0xe4, 1.0)
}
pub fn accent_hover() -> Color {
    rgba(0x4a, 0x94, 0xea, 1.0)
}
pub fn destructive_text() -> Color {
    rgba(0xff, 0x7b, 0x63, 1.0)
}
pub fn field_background() -> Color {
    rgba(0, 0, 0, 0.35)
}
pub fn switch_off() -> Color {
    rgba(255, 255, 255, 0.18)
}
