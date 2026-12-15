//! Subprocess helpers: bounded-time readers and a stdin-fed runner for secrets.

use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

const POLL_INTERVAL: Duration = Duration::from_millis(5);
pub const QUICK_TIMEOUT: Duration = Duration::from_secs(3);
pub const CONNECT_TIMEOUT: Duration = Duration::from_secs(45);

pub struct Output {
    pub success: bool,
    pub text: String,
}

/// Runs a command, optionally feeding `stdin_text`, and kills it after `timeout`.
pub fn run(program: &str, args: &[&str], stdin_text: Option<&str>, timeout: Duration) -> Output {
    run_with_env(program, args, &[], stdin_text, timeout)
}

/// `run` with extra environment variables, e.g. `LC_ALL=C` for messages that are matched as text.
pub fn run_with_env(program: &str, args: &[&str], env: &[(&str, &str)], stdin_text: Option<&str>, timeout: Duration) -> Output {
    let failed = Output { success: false, text: String::new() };
    let stdin = if stdin_text.is_some() { Stdio::piped() } else { Stdio::null() };
    let spawned = Command::new(program)
        .args(args)
        .envs(env.iter().copied())
        .stdin(stdin)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn();
    let Ok(mut child) = spawned else { return failed };
    if let (Some(text), Some(mut pipe)) = (stdin_text, child.stdin.take()) {
        let _ = writeln!(pipe, "{text}");
    }
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if Instant::now() < deadline => thread::sleep(POLL_INTERVAL),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return failed;
            }
        }
    };
    let mut text = String::new();
    if let Some(mut stdout) = child.stdout.take() {
        let _ = stdout.read_to_string(&mut text);
    }
    if !status.success() {
        let mut errors = String::new();
        if let Some(mut stderr) = child.stderr.take() {
            let _ = stderr.read_to_string(&mut errors);
        }
        text.push_str(&errors);
    }
    Output { success: status.success(), text }
}

pub fn read(program: &str, args: &[&str]) -> String {
    run(program, args, None, QUICK_TIMEOUT).text
}
