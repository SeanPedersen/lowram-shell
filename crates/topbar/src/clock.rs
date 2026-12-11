//! The bar's time and date strings on top of the shared locale-aware clock.

pub use gfx::clock::{format_tm, init_locale, local_tm, until_next_minute};

use gfx::clock::format_local;

const TIME_FORMAT: &str = "%H:%M";
const DATE_FORMAT: &str = "%a %-d %b";

#[derive(Clone, PartialEq, Eq, Default)]
pub struct ClockText {
    pub time: String,
    pub date: String,
}

pub fn now() -> ClockText {
    ClockText { time: format_local(TIME_FORMAT), date: format_local(DATE_FORMAT) }
}
