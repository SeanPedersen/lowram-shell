//! Low-RAM notification daemon for wlroots compositors (replaces mako): serves
//! `org.freedesktop.Notifications` and shows cards top-right, in the style of the system menu.
//! The bus name doubles as the single-instance lock.
//!
//! Usage: `notifications [--dump <file.png>]`

#![forbid(unsafe_code)]

mod app;
mod bus;
mod icon;
mod markup;
mod model;
mod render;
mod theme;
mod ui;

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.first().map(String::as_str) {
        Some("--dump") => render::dump_png(args.get(1).map(String::as_str).unwrap_or("notifications.png")),
        Some(other) => Err(format!("unknown argument {other}; usage: notifications [--dump <file.png>]")),
        None => app::run(),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("notifications: {error}");
            ExitCode::FAILURE
        }
    }
}
