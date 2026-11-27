//! Detached application launching with a log of what was run and how it ended.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::unix::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

const LOG_DIR: &str = "lowram-shell";
const LOG_FILE: &str = "dock.log";

fn log_path() -> Option<PathBuf> {
    let state_home = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state")))?;
    Some(state_home.join(LOG_DIR).join(LOG_FILE))
}

fn open_log() -> Option<File> {
    let path = log_path()?;
    std::fs::create_dir_all(path.parent()?).ok()?;
    OpenOptions::new().create(true).append(true).open(path).ok()
}

/// Appends one timestamped line to the dock log (best effort).
pub fn log(message: &str) {
    let seconds = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |elapsed| elapsed.as_secs());
    if let Some(mut file) = open_log() {
        let _ = writeln!(file, "[{seconds}] {message}");
    }
}

/// Runs `exec` through the shell in its own process group. Its output goes to the log and a
/// waiter thread reaps it and records the exit status.
pub fn launch(exec: &str) {
    log(&format!("launch: {exec}"));
    let stdio = |file: Option<File>| file.map_or_else(Stdio::null, Stdio::from);
    let spawned = Command::new("sh")
        .args(["-c", exec])
        .stdin(Stdio::null())
        .stdout(stdio(open_log()))
        .stderr(stdio(open_log()))
        .process_group(0)
        .spawn();
    match spawned {
        Ok(mut child) => {
            let command = exec.to_owned();
            thread::spawn(move || match child.wait() {
                Ok(status) => log(&format!("exited ({status}): {command}")),
                Err(error) => log(&format!("wait failed ({error}): {command}")),
            });
        }
        Err(error) => log(&format!("spawn failed ({error}): {exec}")),
    }
}
