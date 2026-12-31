//! Low-RAM settings window for Wi-Fi, Bluetooth, Power and Auto-Start (replaces
//! gnome-control-center panels and nm-connection-editor / blueman for everyday use).
//! Exits when the window closes.
//!
//! Usage: `lowram-settings [wifi|bluetooth|power|autostart | --dump <page> <file.png> [--prompt|--prompt-shown] [--expand]]`

#![forbid(unsafe_code)]

mod app;
mod autostart;
mod bluetooth;
mod cmd;
mod model;
mod portal;
mod power;
mod render;
mod theme;
mod ui;
mod wifi;

use model::Page;
use std::process::ExitCode;

fn parse_page(word: Option<&str>) -> Result<Page, String> {
    match word {
        None | Some("wifi") => Ok(Page::Wifi),
        Some("bluetooth") => Ok(Page::Bluetooth),
        Some("power") => Ok(Page::Power),
        Some("autostart") => Ok(Page::Autostart),
        Some(other) => Err(format!("unknown page '{other}' (expected wifi, bluetooth, power or autostart)")),
    }
}

fn run(args: &[String]) -> Result<(), String> {
    let arg = |index: usize| args.get(index).map(String::as_str);
    match arg(0) {
        Some("--dump") => {
            let has = |flag: &str| args.iter().any(|a| a == flag);
            let prompt = (has("--prompt") || has("--prompt-shown")).then(|| has("--prompt-shown"));
            render::dump_png(parse_page(arg(1))?, prompt, has("--expand"), arg(2).unwrap_or("settings.png"))
        }
        page => app::run(parse_page(page)?),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("settings: {error}");
            ExitCode::FAILURE
        }
    }
}
