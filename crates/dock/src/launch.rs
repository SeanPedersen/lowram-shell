//! Detached application launching.

use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::thread;

/// Runs an `Exec` line through the shell in its own process group; a waiter thread reaps it.
pub fn launch(exec: &str) {
    let spawned = Command::new("sh")
        .args(["-c", exec])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn();
    if let Ok(mut child) = spawned {
        thread::spawn(move || {
            let _ = child.wait();
        });
    }
}
