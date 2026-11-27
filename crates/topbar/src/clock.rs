//! Local time and date strings via libc `strftime`, so month and weekday names follow the user's locale.

use std::ffi::CString;

const TIME_FORMAT: &str = "%H:%M";
const DATE_FORMAT: &str = "%a %-d %b";
const FORMAT_BUFFER_BYTES: usize = 64;
const SECONDS_PER_MINUTE: i32 = 60;

#[derive(Clone, PartialEq, Eq, Default)]
pub struct ClockText {
    pub time: String,
    pub date: String,
}

/// Adopts the locale from the environment; call once at startup.
pub fn init_locale() {
    // SAFETY: called once on the main thread before any other thread exists; the empty string is valid.
    unsafe { libc::setlocale(libc::LC_TIME, c"".as_ptr()) };
}

/// Current local broken-down time.
pub fn local_tm() -> Option<libc::tm> {
    // SAFETY: `now` and `broken_down` are valid for the call.
    unsafe {
        let now = libc::time(std::ptr::null_mut());
        let mut broken_down: libc::tm = std::mem::zeroed();
        (!libc::localtime_r(&now, &mut broken_down).is_null()).then_some(broken_down)
    }
}

pub fn format_tm(format: &str, broken_down: &libc::tm) -> String {
    let Ok(format) = CString::new(format) else { return String::new() };
    let mut buffer = [0u8; FORMAT_BUFFER_BYTES];
    // SAFETY: `strftime` writes at most `buffer.len()` bytes and returns how many.
    let written = unsafe { libc::strftime(buffer.as_mut_ptr().cast(), buffer.len(), format.as_ptr(), broken_down) };
    String::from_utf8_lossy(&buffer[..written]).into_owned()
}

fn format_local(format: &str) -> String {
    local_tm().map(|broken_down| format_tm(format, &broken_down)).unwrap_or_default()
}

/// Time until the displayed minute changes, so the clock is redrawn exactly when needed.
pub fn until_next_minute() -> std::time::Duration {
    let seconds_into_minute = local_tm().map_or(0, |broken_down| broken_down.tm_sec.clamp(0, SECONDS_PER_MINUTE - 1));
    std::time::Duration::from_secs((SECONDS_PER_MINUTE - seconds_into_minute) as u64)
}

pub fn now() -> ClockText {
    ClockText { time: format_local(TIME_FORMAT), date: format_local(DATE_FORMAT) }
}
