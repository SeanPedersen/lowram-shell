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
    let stdin = if stdin_text.is_some() { Stdio::piped() } else { Stdio::null() };
    let mut child = match Command::new(program)
        .args(args)
        .envs(env.iter().copied())
        .stdin(stdin)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(error) => return Output { success: false, text: format!("Cannot start {program}: {error}") },
    };
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    thread::scope(|scope| {
        // Drain both streams while the child runs so a verbose failure cannot fill a pipe.
        let stdout = scope.spawn(move || read_pipe(stdout));
        let stderr = scope.spawn(move || read_pipe(stderr));
        if let (Some(text), Some(mut pipe)) = (stdin_text, child.stdin.take()) {
            let _ = writeln!(pipe, "{text}");
        }
        let deadline = Instant::now() + timeout;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break Ok(status),
                Ok(None) if Instant::now() < deadline => thread::sleep(POLL_INTERVAL),
                Ok(None) => break Err(format!("{program} timed out after {} seconds", timeout.as_secs())),
                Err(error) => break Err(format!("Cannot wait for {program}: {error}")),
            }
        };
        if status.is_err() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let mut text = stdout.join().unwrap();
        let errors = stderr.join().unwrap();
        let success = status.as_ref().is_ok_and(|status| status.success());
        if !success && !errors.is_empty() {
            if !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
            text.push_str(&errors);
        }
        if let Err(error) = status {
            text.insert_str(0, &format!("{error}\n"));
        }
        Output { success, text }
    })
}

fn read_pipe(mut pipe: impl Read) -> String {
    let mut bytes = Vec::new();
    let _ = pipe.read_to_end(&mut bytes);
    String::from_utf8_lossy(&bytes).into_owned()
}

pub fn read(program: &str, args: &[&str]) -> String {
    run(program, args, None, QUICK_TIMEOUT).text
}
