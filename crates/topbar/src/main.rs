//! Low-RAM top bar for wlroots compositors: custom text on the left (`bartext`), the clock and
//! date centered on the screen, and a power button that toggles the system menu on the right.

#![forbid(unsafe_code)]

mod app;
mod bartext;
mod calendar;
mod calendar_ui;
mod clock;
mod launch;
mod menu_ui;
mod polkit;
mod power_inhibit;
mod preview;
mod status;
mod system_bus;
mod theme;
mod tray;
mod ui;
mod watch;

use std::fs::{File, OpenOptions};
use std::process::ExitCode;

const LOCK_FILE_NAME: &str = "lowram-topbar.lock";

/// Single instance: the lock lives as long as the returned file handle.
fn acquire_instance_lock() -> Option<File> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let file = OpenOptions::new().create(true).write(true).truncate(false).open(dir.join(LOCK_FILE_NAME)).ok()?;
    file.try_lock().ok()?;
    Some(file)
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--dump") {
        return report(preview::dump_png(args.get(1).map(String::as_str).unwrap_or("topbar.png")));
    }
    if args.first().map(String::as_str) == Some("--dump-calendar") {
        return report(preview::dump_calendar_png(args.get(1).map(String::as_str).unwrap_or("topbar-calendar.png")));
    }
    let Some(_lock) = acquire_instance_lock() else {
        eprintln!("topbar: already running");
        return ExitCode::SUCCESS;
    };
    report(app::run())
}

fn report(result: Result<(), String>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("topbar: {error}");
            ExitCode::FAILURE
        }
    }
}
