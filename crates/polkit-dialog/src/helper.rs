//! Password check through polkit's privileged helper, which runs PAM and tells polkitd the result.
//! polkit 127+ offers it as a systemd socket; older versions ship a setuid program instead.
//!
//! Line protocol: we send `user` (socket only) and `cookie`; the helper sends PAM messages
//! (C-escaped), expects one line per prompt and ends with `SUCCESS` or `FAILURE`.
//!
//! An attempt starts only once a password was typed: closing an open PAM prompt would count as a
//! failed login for `pam_faillock`, so merely cancelling the dialog could lock the account.

use auth_ui::Secret;
use std::io::{self, BufRead, BufReader, Write};
use std::net::Shutdown;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::process::{Child, Command};
use std::sync::mpsc::{Receiver, Sender, channel};

const HELPER_SOCKET: &str = "/run/polkit/agent-helper.socket";
const SETUID_HELPERS: [&str; 3] = [
    "/usr/lib/polkit-1/polkit-agent-helper-1",
    "/usr/libexec/polkit-agent-helper-1",
    "/usr/lib/policykit-1/polkit-agent-helper-1",
];

#[derive(Debug, PartialEq)]
pub enum Event {
    /// PAM wants more than the password that started the attempt (e.g. a one-time code).
    Prompt { label: String, echo: bool },
    Message(String),
    Finished(Outcome),
}

#[derive(Debug, PartialEq)]
pub enum Outcome {
    Authorized,
    Denied,
    Broken(String),
}

/// A running password check; dropping it aborts the helper.
pub struct Attempt {
    stream: UnixStream,
    answers: Sender<Secret>,
}

impl Attempt {
    pub fn start(user: &str, cookie: &str, password: Secret, report: impl Fn(Event) + Send + 'static) -> io::Result<Self> {
        let (stream, child) = connect(user)?;
        let header = match child {
            Some(_) => format!("{cookie}\n"),
            None => format!("{user}\n{cookie}\n"),
        };
        let (answers, more_answers) = channel();
        let worker_stream = stream.try_clone()?;
        std::thread::Builder::new().name("polkit-helper".to_owned()).spawn(move || {
            let outcome = converse(&worker_stream, &header, password, &more_answers, &report)
                .unwrap_or_else(|error| Outcome::Broken(format!("The authentication helper failed: {error}")));
            report(Event::Finished(outcome));
            let _ = worker_stream.shutdown(Shutdown::Both);
            if let Some(mut child) = child {
                let _ = child.wait();
            }
        })?;
        Ok(Self { stream, answers })
    }

    pub fn answer(&self, secret: Secret) {
        let _ = self.answers.send(secret);
    }
}

impl Drop for Attempt {
    fn drop(&mut self) {
        let _ = self.stream.shutdown(Shutdown::Both);
    }
}

fn connect(user: &str) -> io::Result<(UnixStream, Option<Child>)> {
    let socket_error = match UnixStream::connect(HELPER_SOCKET) {
        Ok(stream) => return Ok((stream, None)),
        Err(error) => error,
    };
    let Some(program) = SETUID_HELPERS.iter().find(|path| std::path::Path::new(path).exists()) else {
        return Err(socket_error);
    };
    let (ours, theirs) = UnixStream::pair()?;
    let input = OwnedFd::from(theirs.try_clone()?);
    let child = Command::new(program).arg(user).stdin(input).stdout(OwnedFd::from(theirs)).spawn()?;
    Ok((ours, Some(child)))
}

fn converse(stream: &UnixStream, header: &str, password: Secret, answers: &Receiver<Secret>, report: &impl Fn(Event)) -> io::Result<Outcome> {
    let mut writer = stream;
    writer.write_all(header.as_bytes())?;
    let mut password = Some(password);
    let mut reader = BufReader::new(stream);
    let mut line = Vec::new();
    loop {
        line.clear();
        if reader.read_until(b'\n', &mut line)? == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        let text = unescape(line.strip_suffix(b"\n").unwrap_or(&line));
        let (kind, content) = text.split_once(' ').unwrap_or((&text, ""));
        match kind {
            "SUCCESS" => return Ok(Outcome::Authorized),
            "FAILURE" => return Ok(Outcome::Denied),
            "PAM_ERROR_MSG" | "PAM_TEXT_INFO" => report(Event::Message(content.trim().to_owned())),
            "PAM_PROMPT_ECHO_OFF" | "PAM_PROMPT_ECHO_ON" => {
                let echo = kind == "PAM_PROMPT_ECHO_ON";
                // The typed password only ever answers a hidden prompt.
                let ready = if echo { None } else { password.take() };
                let secret = match ready {
                    Some(secret) => secret,
                    None => {
                        report(Event::Prompt { label: content.trim().trim_end_matches(':').to_owned(), echo });
                        answers.recv().map_err(|_| io::Error::from(io::ErrorKind::BrokenPipe))?
                    }
                };
                writer.write_all(secret.as_str().as_bytes())?;
                writer.write_all(b"\n")?;
            }
            _ => return Err(io::Error::other("unexpected reply")),
        }
    }
}

/// Reverses GLib's `g_strescape` (C escapes, octal for everything outside printable ASCII).
fn unescape(escaped: &[u8]) -> String {
    const MAX_OCTAL_DIGITS: usize = 3;
    let mut bytes = Vec::with_capacity(escaped.len());
    let mut rest = escaped;
    while let Some((&byte, tail)) = rest.split_first() {
        rest = tail;
        if byte != b'\\' {
            bytes.push(byte);
            continue;
        }
        let digits = rest.iter().take(MAX_OCTAL_DIGITS).take_while(|digit| (b'0'..=b'7').contains(digit)).count();
        if digits > 0 {
            let value = rest[..digits].iter().fold(0u32, |value, digit| value * 8 + u32::from(digit - b'0'));
            bytes.push(value as u8);
            rest = &rest[digits..];
            continue;
        }
        let Some((&code, tail)) = rest.split_first() else { break };
        rest = tail;
        bytes.push(match code {
            b'n' => b'\n',
            b't' => b'\t',
            b'r' => b'\r',
            b'b' => 0x08,
            b'f' => 0x0c,
            b'v' => 0x0b,
            other => other,
        });
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn secret(text: &str) -> Secret {
        let mut secret = Secret::default();
        secret.push(text);
        secret
    }

    /// Runs a conversation against a scripted helper; returns the outcome, events and sent bytes.
    fn play(script: &str, extra_answers: &[&str]) -> (io::Result<Outcome>, Vec<Event>, String) {
        let (ours, theirs) = UnixStream::pair().unwrap();
        (&theirs).write_all(script.as_bytes()).unwrap();
        theirs.shutdown(Shutdown::Write).unwrap();
        let (sender, answers) = channel();
        for answer in extra_answers {
            sender.send(secret(answer)).unwrap();
        }
        drop(sender);
        let events = RefCell::new(Vec::new());
        let outcome = converse(&ours, "ada\ncookie\n", secret("pw"), &answers, &|event| events.borrow_mut().push(event));
        drop(ours);
        let sent = io::read_to_string(theirs).unwrap();
        (outcome, events.into_inner(), sent)
    }

    #[test]
    fn answers_the_first_hidden_prompt_with_the_password() {
        let (outcome, events, sent) = play("PAM_PROMPT_ECHO_OFF Password: \nSUCCESS\n", &[]);
        assert_eq!(outcome.unwrap(), Outcome::Authorized);
        assert!(events.is_empty());
        assert_eq!(sent, "ada\ncookie\npw\n");
    }

    #[test]
    fn asks_the_user_for_further_prompts() {
        let script = "PAM_PROMPT_ECHO_ON Token name: \nPAM_PROMPT_ECHO_OFF Password: \nPAM_PROMPT_ECHO_OFF Code:\nSUCCESS\n";
        let (outcome, events, sent) = play(script, &["key", "123"]);
        assert_eq!(outcome.unwrap(), Outcome::Authorized);
        let prompt = |label: &str, echo| Event::Prompt { label: label.to_owned(), echo };
        assert_eq!(events, [prompt("Token name", true), prompt("Code", false)]);
        assert_eq!(sent, "ada\ncookie\nkey\npw\n123\n");
    }

    #[test]
    fn reports_messages_and_denial() {
        let (outcome, events, _) = play("PAM_TEXT_INFO Locked \\342\\200\\234now\\342\\200\\235\nFAILURE\n", &[]);
        assert_eq!(outcome.unwrap(), Outcome::Denied);
        assert_eq!(events, [Event::Message("Locked “now”".to_owned())]);
    }

    #[test]
    fn never_mistakes_a_lost_or_garbled_connection_for_an_answer() {
        assert!(play("", &[]).0.is_err());
        assert!(play("SUCCESSFUL\n", &[]).0.is_err());
        assert!(play("PAM_TEXT_INFO SUCCESS\n", &[]).0.is_err());
    }
}
