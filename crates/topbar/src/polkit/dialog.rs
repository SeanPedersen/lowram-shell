//! One run of `lowram-polkit-dialog`: the request goes to its stdin (see `request.rs` there), the
//! verdict is its exit status. Closing the pipe, also by our own death, makes the dialog go away.

use futures_channel::oneshot;
use std::io::Write;
use std::path::Path;
use std::process::{Command, ExitStatus, Stdio};

const EXIT_AUTHORIZED: i32 = 0;
const EXIT_CANCELLED: i32 = 1;

pub struct Request {
    pub cookie: String,
    pub user: String,
    pub is_own_account: bool,
    pub message: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Verdict {
    Authorized,
    Cancelled,
}

fn encode(request: &Request) -> String {
    let account = if request.is_own_account { "own" } else { "other" };
    let fields = [&request.cookie, &request.user, account, &request.message];
    fields.map(|field| field.replace('\0', "") + "\0").concat()
}

fn verdict(status: ExitStatus) -> Result<Verdict, String> {
    match status.code() {
        Some(EXIT_AUTHORIZED) => Ok(Verdict::Authorized),
        Some(EXIT_CANCELLED) => Ok(Verdict::Cancelled),
        _ => Err(format!("ended with {status}")),
    }
}

/// Dropping the returned future withdraws the request.
pub async fn ask(program: &Path, request: &Request) -> Result<Verdict, String> {
    let mut child = Command::new(program).stdin(Stdio::piped()).stdout(Stdio::null()).spawn().map_err(|error| error.to_string())?;
    // Kept open until the dialog ended or this future is dropped. `wait` would close it otherwise.
    let mut pipe = child.stdin.take().ok_or("no stdin")?;
    let (report, ended) = oneshot::channel();
    std::thread::spawn(move || {
        let _ = report.send(child.wait());
    });
    pipe.write_all(encode(request).as_bytes()).map_err(|error| error.to_string())?;
    let status = ended.await.map_err(|error| error.to_string())?;
    verdict(status.map_err(|error| error.to_string())?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn ask_script(name: &str, body: &str) -> Result<Verdict, String> {
        let path = std::env::current_exe().unwrap().with_file_name(format!("lowram-dialog-{}-{name}", std::process::id()));
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o700)).unwrap();
        let request = Request { cookie: "c-1".into(), user: "ada".into(), is_own_account: true, message: "Two\nlines".into() };
        let result = zbus::block_on(ask(&path, &request));
        std::fs::remove_file(&path).unwrap();
        result
    }

    #[test]
    fn exit_status_is_the_verdict_and_only_zero_authorizes() {
        assert_eq!(ask_script("ok", "head -c 22 >/dev/null; exit 0"), Ok(Verdict::Authorized));
        assert_eq!(ask_script("cancel", "head -c 22 >/dev/null; exit 1"), Ok(Verdict::Cancelled));
        assert!(ask_script("crash", "head -c 22 >/dev/null; kill -9 $$").is_err());
    }

    #[test]
    fn encodes_nul_terminated_fields() {
        let request = Request { cookie: "c\0-1".into(), user: "root".into(), is_own_account: false, message: "Hi".into() };
        assert_eq!(encode(&request), "c-1\0root\0other\0Hi\0");
    }
}
