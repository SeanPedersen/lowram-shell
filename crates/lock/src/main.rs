//! GNOME-style screen locker on `ext-session-lock`. The password is checked with PAM.
//!
//! Usage: `lowram-lock [--blank]` locks now; `lowram-lock --daemon` stays resident and locks on
//! idle, before suspend and on `loginctl lock-session`; `lowram-lock --check-password` asks for the
//! password and verifies it without locking; `lowram-lock --dump <screen> <file.png>`.
//!
//! Prints `locked` on stdout once the compositor confirms, which the daemon waits for.

mod account;
mod config;
mod daemon;
#[allow(unsafe_code)]
mod pam;
mod terminal;
mod wallpaper;

use auth_ui::{Backdrop, Controller, Kind, Model, Options, Reply, ReplySender, Secret};
use std::io::Write;
use std::process::ExitCode;
use std::time::Duration;

const BLANK_AFTER: Duration = Duration::from_secs(30);
pub const LOCKED_LINE: &str = "locked";

struct Unlocker;

impl Controller for Unlocker {
    fn submit(&mut self, model: &Model, secret: Secret, reply: ReplySender) {
        let username = model.username().to_owned();
        std::thread::spawn(move || {
            let outcome = match pam::authenticate(&username, &secret) {
                Ok(()) => Reply::Granted,
                Err(_) => Reply::Denied(String::new()),
            };
            let _ = reply.send(outcome);
        });
    }

    fn locked(&mut self) {
        // The daemon may already have closed the pipe; that is not an error.
        let mut stdout = std::io::stdout();
        let _ = writeln!(stdout, "{LOCKED_LINE}").and_then(|()| stdout.flush());
    }
}

fn model() -> Result<Model, String> {
    let user = account::current_user().ok_or("cannot determine the current user")?;
    Ok(Model::new(Kind::Lock, vec![user]))
}

fn backdrop() -> Backdrop {
    Backdrop::wallpaper(wallpaper::current().as_deref())
}

fn lock(start_blanked: bool) -> Result<(), String> {
    let options = Options { backdrop: backdrop(), blank_after: BLANK_AFTER, start_blanked };
    auth_ui::run(model()?, options, Unlocker)
}

/// Lets a new installation prove that unlocking works before the screen is ever locked.
fn check_password() -> Result<(), String> {
    let secret = terminal::read_password().map_err(|error| error.to_string())?;
    if secret.is_empty() {
        return Err("nothing typed, so nothing was checked".to_owned());
    }
    let model = model()?;
    pam::authenticate(model.username(), &secret).map_err(|code| format!("password rejected (PAM code {code})"))?;
    println!("password accepted");
    Ok(())
}

fn main() -> ExitCode {
    gfx::clock::init_locale();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |index: usize, default: &'static str| args.get(index).map(String::as_str).unwrap_or(default);
    let result = match args.first().map(String::as_str) {
        None => lock(false),
        Some("--blank") => lock(true),
        Some("--daemon") => daemon::run(),
        Some("--check-password") => check_password(),
        Some("--dump") => model().and_then(|model| auth_ui::dump_png(model, &backdrop(), arg(1, "shield"), arg(2, "lock.png"))),
        Some(other) => Err(format!("unknown argument {other}")),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("lowram-lock: {error}");
            ExitCode::FAILURE
        }
    }
}
