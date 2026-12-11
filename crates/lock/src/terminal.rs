//! Password prompt for `--check-password`: asks on stderr and hides the typing.

use auth_ui::Secret;
use std::io::{BufRead, Write};

/// Reads one line; echo is switched off while stdin is a terminal.
pub fn read_password() -> std::io::Result<Secret> {
    // SAFETY: `termios` is plain data that `tcgetattr` fills for the valid stdin descriptor.
    let original = unsafe {
        let mut settings: libc::termios = std::mem::zeroed();
        (libc::tcgetattr(libc::STDIN_FILENO, &mut settings) == 0).then_some(settings)
    };
    let set = |settings: &libc::termios| {
        // SAFETY: `settings` came from `tcgetattr` on the same descriptor.
        unsafe { libc::tcsetattr(libc::STDIN_FILENO, libc::TCSAFLUSH, settings) };
    };
    if let Some(original) = &original {
        let mut hidden = *original;
        hidden.c_lflag &= !libc::ECHO;
        // Typed-ahead input is discarded here, so a stray Enter cannot answer the prompt.
        set(&hidden);
        eprint!("Password: ");
        std::io::stderr().flush()?;
    }
    let mut line = String::new();
    let read = std::io::stdin().lock().read_line(&mut line);
    if let Some(original) = &original {
        set(original);
        eprintln!();
    }
    let mut secret = Secret::default();
    secret.push(&line);
    read.map(|_| secret)
}
