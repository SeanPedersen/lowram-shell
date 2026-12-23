//! Captive portal detection: asks plain-HTTP check pages itself and returns the page the portal
//! redirects to. The browser cannot do this step: with HTTPS-only mode it upgrades the check URL,
//! and a portal can only reset an intercepted TLS connection, not redirect it.

use crate::cmd;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

const CURL: &str = "curl";
/// Appends a last line `<status> <redirect target>` to the body; curl makes the target absolute.
const CURL_REPORT: &str = "\n%{http_code} %{redirect_url}";
/// Long enough for two TCP SYN retransmits (after 1 s and 3 s): public Wi-Fi drops packets.
const CURL_MAX_SECONDS: &str = "5";
const CURL_KILL_TIMEOUT: Duration = Duration::from_secs(6);
/// A portal may reject the first requests right after association.
const ROUNDS: usize = 2;
const RETRY_DELAY: Duration = Duration::from_secs(1);

struct Check {
    url: &'static str,
    online_status: &'static str,
    online_body: &'static str,
}

/// Different operators, since portals may allow-list or block single hosts.
const CHECKS: [Check; 3] = [
    Check { url: "http://nmcheck.gnome.org/check_network_status.txt", online_status: "200", online_body: "NetworkManager is online" },
    Check { url: "http://connectivitycheck.gstatic.com/generate_204", online_status: "204", online_body: "" },
    Check { url: "http://detectportal.firefox.com/success.txt", online_status: "200", online_body: "success" },
];

#[derive(Clone, Debug, PartialEq)]
pub enum Access {
    Online,
    /// Blocked by a portal with this sign-in page.
    Portal(String),
    /// No usable answer: no internet, or a portal that does not name its page.
    Unknown,
}

/// Blocks until the first conclusive answer, or until every round has failed.
pub fn detect() -> Access {
    for round in 0..ROUNDS {
        if round > 0 {
            thread::sleep(RETRY_DELAY);
        }
        if let Some(access) = ask_all() {
            return access;
        }
    }
    Access::Unknown
}

/// Asks all checks at once; slower requests are left to end on their own.
fn ask_all() -> Option<Access> {
    let (sender, answers) = mpsc::channel();
    for check in &CHECKS {
        let sender = sender.clone();
        thread::spawn(move || sender.send(request(check)));
    }
    drop(sender);
    answers.into_iter().find(|access| *access != Access::Unknown)
}

fn request(check: &Check) -> Access {
    // `-q` first: ignore the user's curlrc.
    let args = ["-q", "-s", "--noproxy", "*", "--max-time", CURL_MAX_SECONDS, "-w", CURL_REPORT, check.url];
    let output = cmd::run(CURL, &args, None, CURL_KILL_TIMEOUT);
    if !output.success {
        return Access::Unknown;
    }
    parse_answer(&output.text, check)
}

fn parse_answer(output: &str, check: &Check) -> Access {
    let Some((body, report)) = output.rsplit_once('\n') else { return Access::Unknown };
    let (status, redirect) = report.split_once(' ').unwrap_or((report, ""));
    if is_web_url(redirect) {
        return Access::Portal(redirect.to_owned());
    }
    if status == check.online_status && body.trim() == check.online_body {
        return Access::Online;
    }
    meta_refresh_target(body).map_or(Access::Unknown, Access::Portal)
}

/// Target of `<meta http-equiv="refresh" content="0;url=https://…">`, absolute URLs only.
fn meta_refresh_target(html: &str) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let refresh = lower.find("http-equiv=\"refresh\"").or_else(|| lower.find("http-equiv='refresh'"))?;
    let start = refresh + lower[refresh..].find("url=")? + "url=".len();
    let target = html[start..].trim_start_matches(['\'', '"', ' ']);
    let end = target.find(['\'', '"', '>', ' ']).unwrap_or(target.len());
    let url = target[..end].replace("&amp;", "&");
    is_web_url(&url).then_some(url)
}

/// The network controls this text and it is handed to `xdg-open`: web pages only.
fn is_web_url(url: &str) -> bool {
    url.starts_with("http://") || url.starts_with("https://")
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT_CHECK: &Check = &CHECKS[0];
    const EMPTY_CHECK: &Check = &CHECKS[1];

    #[test]
    fn expected_answers_are_online() {
        assert_eq!(parse_answer("NetworkManager is online\n\n200 ", TEXT_CHECK), Access::Online);
        assert_eq!(parse_answer("\n204 ", EMPTY_CHECK), Access::Online);
    }

    #[test]
    fn redirect_names_the_sign_in_page() {
        let answer = parse_answer("<html>moved</html>\n302 https://portal.example/", TEXT_CHECK);
        assert_eq!(answer, Access::Portal("https://portal.example/".to_owned()));
    }

    #[test]
    fn meta_refresh_names_the_sign_in_page() {
        let body = "<META HTTP-EQUIV=\"refresh\" CONTENT=\"0; URL='https://portal.example/?a=1&amp;b=2'\">\n200 ";
        assert_eq!(parse_answer(body, TEXT_CHECK), Access::Portal("https://portal.example/?a=1&b=2".to_owned()));
    }

    #[test]
    fn foreign_or_unsafe_answers_are_unknown() {
        assert_eq!(parse_answer("<html>Welcome</html>\n200 ", TEXT_CHECK), Access::Unknown);
        assert_eq!(parse_answer("\n302 file:///etc/passwd", TEXT_CHECK), Access::Unknown);
        assert_eq!(parse_answer("", TEXT_CHECK), Access::Unknown);
    }

    /// Needs a network: `cargo test -p settings live_detection -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn live_detection() {
        println!("{:?}", detect());
    }
}
