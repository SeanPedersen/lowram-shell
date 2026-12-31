//! Low-RAM dock for wlroots compositors: pinned favorites plus running apps, intellihide and a
//! bottom-edge hover strip, all in one process (replaces ironbar, dock-hotspot and dock-intellihide).

#![forbid(unsafe_code)]

mod app;
mod config;
mod desktop;
mod items;
mod launch;
mod menu;
mod preview;
mod theme;
mod toplevels;
mod ui;
mod visibility;
mod window_list;

use std::fs::{File, OpenOptions};
use std::process::ExitCode;

const LOCK_FILE_NAME: &str = "lowram-dock.lock";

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
        let path = args.get(1).map(String::as_str).unwrap_or("dock.png");
        return report(preview::dump_png(path));
    }
    if args.first().map(String::as_str) == Some("--dump-windows") {
        let path = args.get(1).map(String::as_str).unwrap_or("dock-windows.png");
        return report(preview::dump_window_list_png(path));
    }
    if args.first().map(String::as_str) == Some("--dump-menu") {
        let path = args.get(1).map(String::as_str).unwrap_or("dock-menu.png");
        return report(preview::dump_menu_png(path));
    }
    let Some(_lock) = acquire_instance_lock() else {
        eprintln!("dock: already running");
        return ExitCode::SUCCESS;
    };
    report(app::run())
}

fn report(result: Result<(), String>) -> ExitCode {
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("dock: {error}");
            ExitCode::FAILURE
        }
    }
}
