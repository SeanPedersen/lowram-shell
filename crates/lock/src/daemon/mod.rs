//! Resident lock triggers, with zero periodic wakeups: compositor idle notifications on the main
//! thread and logind signals on a worker. Both start the locker as a separate process, so the
//! daemon never holds UI memory and a UI failure cannot take the triggers down.

mod idle;
mod system;

use crate::config::Config;
use std::fs::{File, OpenOptions};
use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};

const INSTANCE_LOCK_NAME: &str = "lowram-lock-daemon.lock";

/// Starts the locker and returns once the screen is locked (or the locker gave up, e.g. because
/// the session already is locked).
fn lock_and_wait(extra_args: &[&str]) {
    let Ok(program) = std::env::current_exe() else { return };
    let child = Command::new(program).args(extra_args).stdout(Stdio::piped()).spawn();
    let Ok(mut child) = child.inspect_err(|error| eprintln!("lowram-lock: cannot start the locker: {error}")) else { return };
    if let Some(stdout) = child.stdout.take() {
        let _ = BufReader::new(stdout).read_line(&mut String::new());
    }
    std::thread::spawn(move || child.wait());
}

fn acquire_instance_lock() -> Option<File> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")?;
    let path = std::path::Path::new(&dir).join(INSTANCE_LOCK_NAME);
    let file = OpenOptions::new().create(true).write(true).truncate(false).open(path).ok()?;
    file.try_lock().ok()?;
    Some(file)
}

pub fn run() -> Result<(), String> {
    let Some(_instance) = acquire_instance_lock() else {
        eprintln!("lowram-lock: daemon already running");
        return Ok(());
    };
    let config = Config::load();
    let on_suspend = config.on_suspend;
    std::thread::spawn(move || {
        if let Err(error) = system::watch(on_suspend) {
            eprintln!("lowram-lock: suspend and lock-session triggers disabled: {error}");
        }
    });
    idle::watch(&config)
}
