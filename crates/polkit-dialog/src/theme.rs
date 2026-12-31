//! Design tokens of the dialog (logical pixels), matching the system menu and the login screen.

use gfx::Color;
use gfx::draw::rgba;

pub const FONT_FAMILY: &str = "Adwaita Sans";
pub const ICON_DIRS: [&str; 2] = ["/usr/share/icons/Adwaita/symbolic/status", "/usr/share/icons/Adwaita/symbolic/actions"];
pub const LOCK_ICON: &str = "system-lock-screen-symbolic";
pub const REVEAL_ICON: &str = "view-reveal-symbolic";
pub const CONCEAL_ICON: &str = "view-conceal-symbolic";

pub const CARD_WIDTH: f32 = 400.0;
pub const CARD_RADIUS: f32 = 18.0;
pub const CARD_PADDING: f32 = 24.0;
pub const CARD_BORDER: f32 = 1.0;
pub const FOCUS_BORDER: f32 = 2.0;
pub const PILL_RADIUS: f32 = 99.0;

pub const BADGE_SIZE: f32 = 48.0;
pub const BADGE_ICON_SIZE: f32 = 22.0;
pub const SMALL_ICON_SIZE: f32 = 16.0;

pub const TITLE_SIZE: f32 = 17.0;
pub const TEXT_SIZE: f32 = 13.5;
pub const SMALL_TEXT_SIZE: f32 = 12.0;
pub const MESSAGE_MAX_LINES: usize = 6;
pub const NOTICE_MAX_LINES: usize = 3;

pub const GAP: f32 = 8.0;
pub const BLOCK_GAP: f32 = 16.0;
pub const NOTICE_GAP: f32 = 14.0;

pub const FIELD_HEIGHT: f32 = 40.0;
pub const FIELD_RADIUS: f32 = 12.0;
pub const FIELD_PADDING: f32 = 14.0;
pub const REVEAL_INSET: f32 = 5.0;
pub const PASSWORD_DOT: f32 = 7.0;
pub const PASSWORD_DOT_GAP: f32 = 4.0;
pub const CARET_WIDTH: f32 = 1.5;
pub const CARET_HEIGHT: f32 = 18.0;
pub const BUTTON_HEIGHT: f32 = 38.0;
pub const DISABLED_OPACITY: f32 = 0.45;

/// Premultiplied ARGB pixel that darkens the screen behind the dialog.
pub const DIM_PIXEL: [u8; 4] = 0x8c00_0000_u32.to_ne_bytes();

pub fn card_background() -> Color {
    rgba(0x24, 0x24, 0x24, 1.0)
}
pub fn card_border() -> Color {
    rgba(255, 255, 255, 0.08)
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
pub fn warning_text() -> Color {
    rgba(0xf8, 0xe4, 0x5c, 1.0)
}
pub fn error_text() -> Color {
    rgba(0xff, 0x93, 0x8c, 1.0)
}
pub fn control_idle() -> Color {
    rgba(255, 255, 255, 0.09)
}
pub fn control_hover() -> Color {
    rgba(255, 255, 255, 0.16)
}
pub fn accent() -> Color {
    rgba(0x35, 0x84, 0xe4, 1.0)
}
pub fn accent_hover() -> Color {
    rgba(0x4a, 0x92, 0xea, 1.0)
}
