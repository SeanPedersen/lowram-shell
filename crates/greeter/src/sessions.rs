//! Wayland sessions from their `.desktop` files and how greetd should start one.

use crate::greetd::StartSession;
use std::path::Path;

const SESSION_DIR: &str = "/usr/share/wayland-sessions";
const FALLBACK_SHELL: &str = "/bin/sh";
/// Shells known to understand `-l -c`.
const LOGIN_SHELLS: [&str; 4] = ["sh", "bash", "zsh", "fish"];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Session {
    /// File name without extension.
    pub id: String,
    pub name: String,
    exec: String,
    desktop_names: String,
}

impl Session {
    fn parse(id: &str, content: &str) -> Option<Self> {
        let entry = content.lines().map(str::trim).skip_while(|line| *line != "[Desktop Entry]").skip(1);
        let fields: Vec<(&str, &str)> = entry.take_while(|line| !line.starts_with('[')).filter_map(|line| line.split_once('=')).collect();
        let value = |key: &str| fields.iter().find(|(name, _)| name.trim() == key).map(|(_, value)| value.trim());
        if value("Hidden") == Some("true") || value("NoDisplay") == Some("true") {
            return None;
        }
        Some(Self {
            id: id.to_owned(),
            name: value("Name")?.to_owned(),
            exec: value("Exec")?.to_owned(),
            desktop_names: value("DesktopNames").unwrap_or(id).trim_end_matches(';').replace(';', ":"),
        })
    }

    /// Runs the session through the user's login shell so their profile applies, and sends its
    /// output to the journal instead of the console, both as GDM does.
    /// greetd pastes the command into a shell line, hence a single pre-quoted string.
    pub fn start_request(&self, user_shell: Option<&str>) -> StartSession {
        let shell = user_shell
            .filter(|shell| shell.rsplit('/').next().is_some_and(|name| LOGIN_SHELLS.contains(&name)))
            .unwrap_or(FALLBACK_SHELL);
        let quoted = format!("exec systemd-cat --identifier={} {}", self.id, self.exec).replace('\'', r"'\''");
        StartSession {
            command: vec![format!("{shell} -l -c '{quoted}'")],
            environment: vec![
                "XDG_SESSION_TYPE=wayland".to_owned(),
                format!("XDG_SESSION_DESKTOP={}", self.id),
                format!("DESKTOP_SESSION={}", self.id),
                format!("XDG_CURRENT_DESKTOP={}", self.desktop_names),
            ],
        }
    }
}

fn read(path: &Path) -> Option<Session> {
    if path.extension()? != "desktop" {
        return None;
    }
    Session::parse(path.file_stem()?.to_str()?, &std::fs::read_to_string(path).ok()?)
}

pub fn list() -> Vec<Session> {
    let Ok(entries) = std::fs::read_dir(SESSION_DIR) else { return Vec::new() };
    let mut sessions: Vec<Session> = entries.flatten().filter_map(|entry| read(&entry.path())).collect();
    sessions.sort_by_key(|session| session.name.to_lowercase());
    sessions
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_entry_group_and_builds_a_login_shell_command() {
        let content = "[Desktop Entry]\nExec=/usr/lib/wrap /usr/bin/start\nDesktopNames=labwc;wlroots;\nName=Demo\n[Desktop Action x]\nName=Other\n";
        let session = Session::parse("demo", content).unwrap();
        assert_eq!(session.name, "Demo");
        let start = session.start_request(Some("/usr/bin/zsh"));
        assert_eq!(start.command, ["/usr/bin/zsh -l -c 'exec systemd-cat --identifier=demo /usr/lib/wrap /usr/bin/start'"]);
        assert!(start.environment.contains(&"XDG_CURRENT_DESKTOP=labwc:wlroots".to_owned()));
        assert!(session.start_request(Some("/usr/bin/nu")).command[0].starts_with(FALLBACK_SHELL));
    }

    #[test]
    fn skips_hidden_sessions() {
        assert!(Session::parse("x", "[Desktop Entry]\nName=X\nExec=x\nNoDisplay=true\n").is_none());
    }
}
