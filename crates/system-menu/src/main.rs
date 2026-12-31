//! GNOME-style quick settings popover (volume, Wi-Fi, Bluetooth, power mode, power actions)
//! and volume OSD for wlroots compositors. Resident and hidden after `--preload`;
//! a plain invocation toggles the popover, `--volume` steps the volume and shows the OSD.
//!
//! Usage: `system-menu [--preload | --volume raise|lower|mute | --dump <file.png> | --dump-osd <file.png>]`

#![forbid(unsafe_code)]

mod app;
mod backends;
mod ipc;
mod osd;
mod render;
mod theme;
mod ui;

use backends::VolumeStep;
use ipc::Command;
use std::process::ExitCode;

/// Without a resident instance the key still works, just without the OSD.
fn step_volume(word: Option<&str>) -> Result<(), String> {
    let step = word.and_then(VolumeStep::parse).ok_or("--volume expects raise, lower or mute")?;
    if ipc::send(Command::Volume(step)).is_err() {
        backends::step_volume(step);
    }
    Ok(())
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let file_arg = |default: &'static str| args.get(1).map(String::as_str).unwrap_or(default);
    let result = match args.first().map(String::as_str) {
        Some("--dump") => render::dump_png(file_arg("system-menu.png"), args.get(2).is_some_and(|flag| flag == "--expand")),
        Some("--dump-osd") => render::dump_osd_png(file_arg("system-menu-osd.png")),
        Some("--volume") => step_volume(args.get(1).map(String::as_str)),
        Some("--preload") if ipc::is_running() => Ok(()),
        Some("--preload") => app::run(app::StartMode::Hidden),
        _ if ipc::send(Command::Toggle).is_ok() => Ok(()),
        _ => app::run(app::StartMode::Visible),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("system-menu: {error}");
            ExitCode::FAILURE
        }
    }
}
