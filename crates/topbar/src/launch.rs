//! Detached command launching.

use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::thread;

/// Runs `command` through the shell in its own process group; a waiter thread reaps it.
pub fn launch(command: &str) {
    let spawned = Command::new("sh")
        .args(["-c", command])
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

/// Path of a sibling binary installed next to the running executable, falling back to the bare
/// name (PATH lookup). Session autostart often lacks `~/.local/bin` in PATH.
pub fn sibling_binary(name: &str) -> String {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join(name)))
        .filter(|path| path.is_file())
        .map_or_else(|| name.to_owned(), |path| path.to_string_lossy().into_owned())
}

/// Shell command that starts the app of a tray item via its .desktop entry, trying the full id,
/// the id without its `-indicator`/`-client` style suffix, and its first dash-separated word.
pub fn desktop_launch_command(app_id: &str) -> Option<String> {
    let first_word = app_id.split('-').next().unwrap_or_default();
    let candidates = [app_id, first_word];
    let commands: Vec<String> = candidates
        .iter()
        .filter(|candidate| !candidate.is_empty() && candidate.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')))
        .map(|candidate| format!("gtk-launch {candidate}"))
        .collect();
    (!commands.is_empty()).then(|| commands.join(" || "))
}
