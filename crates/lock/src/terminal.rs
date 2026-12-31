//! Password prompt for `--check-password`: asks on stderr and hides the typing.

use auth_ui::Secret;
use nix::sys::termios::{LocalFlags, SetArg, tcgetattr, tcsetattr};
use std::io::{BufRead, Write};

/// Reads one line; echo is switched off while stdin is a terminal.
pub fn read_password() -> std::io::Result<Secret> {
    let stdin = std::io::stdin();
    let original = tcgetattr(&stdin).ok();
    if let Some(original) = &original {
        let mut hidden = original.clone();
        hidden.local_flags.remove(LocalFlags::ECHO);
        // Typed-ahead input is discarded here, so a stray Enter cannot answer the prompt.
        let _ = tcsetattr(&stdin, SetArg::TCSAFLUSH, &hidden);
        eprint!("Password: ");
        std::io::stderr().flush()?;
    }
    let mut line = String::new();
    let read = stdin.lock().read_line(&mut line);
    if let Some(original) = &original {
        let _ = tcsetattr(&stdin, SetArg::TCSAFLUSH, original);
        eprintln!();
    }
    let mut secret = Secret::default();
    secret.push(&line);
    read.map(|_| secret)
}
