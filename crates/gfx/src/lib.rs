//! Tiny software-rendering toolkit shared by the low-RAM shell components:
//! rounded shapes, text (variable fonts) and symbolic/colour SVG icons on a `tiny_skia::Pixmap`.

pub mod app_icons;
#[allow(unsafe_code)]
pub mod clock;
pub mod draw;
pub mod icons;
pub mod text;

pub use app_icons::AppIcons;
pub use draw::Area;
pub use icons::Icons;
pub use text::{Fonts, Weight};
pub use tiny_skia::{Color, Pixmap};
