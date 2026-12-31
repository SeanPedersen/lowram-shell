//! Password dialog for one polkit request, started on demand by `topbar` (the session's polkit
//! agent) and gone afterwards, so it costs no memory while nothing asks for administrator rights.
//!
//! `request` (stdin) -> `app` (Wayland) -> `helper` (password check by polkit's root helper, which
//! reports success straight to polkitd); `model` and `ui` are pure.
//!
//! Exit status: 0 authorized, 1 cancelled, 2 failed.
//! Usage: `lowram-polkit-dialog [--dump prompt|root|checking|error <file.png>]`

#![forbid(unsafe_code)]

mod app;
mod helper;
mod model;
mod render;
mod request;
mod theme;
mod ui;

use app::Verdict;
use std::io::BufReader;
use std::process::ExitCode;

const USAGE: &str = "usage: lowram-polkit-dialog [--dump prompt|root|checking|error <file.png>]";
const EXIT_CANCELLED: u8 = 1;
const EXIT_FAILED: u8 = 2;

fn ask() -> Result<Verdict, String> {
    let mut input = BufReader::new(std::io::stdin());
    let request = request::read(&mut input).map_err(|error| format!("bad request on stdin (started by topbar?): {error}"))?;
    app::run(request, move || request::wait_for_withdrawal(input))
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args.as_slice() {
        [] => ask(),
        ["--dump", sample, path] => render::dump_png(sample, path).map(|()| Verdict::Authorized),
        _ => Err(USAGE.to_owned()),
    };
    match result {
        Ok(Verdict::Authorized) => ExitCode::SUCCESS,
        Ok(Verdict::Cancelled) => ExitCode::from(EXIT_CANCELLED),
        Err(error) => {
            eprintln!("lowram-polkit-dialog: {error}");
            ExitCode::from(EXIT_FAILED)
        }
    }
}
