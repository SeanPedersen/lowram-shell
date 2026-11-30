//! `~/.config/labwc/autostart`: a shell script labwc runs at session start, one command per line.
//! Disabling comments a line out with `DISABLED_MARKER`, so only lines we disabled come back
//! as disabled entries; ordinary comments and shell control lines are not entries.

use std::path::PathBuf;

pub const DISABLED_MARKER: &str = "#[disabled] ";
const SHELL_CONTROL_WORDS: [&str; 17] = [
    "if", "then", "else", "elif", "fi", "for", "while", "do", "done", "case", "esac", "export", "source", ".", "{", "}", "set",
];

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    /// The command as written (trimmed, without the disabled marker); identifies the line.
    pub command: String,
    pub enabled: bool,
}

pub fn path() -> PathBuf {
    super::config_home().join("labwc/autostart")
}

fn is_command(line: &str) -> bool {
    let first = line.split_whitespace().next().unwrap_or("");
    let lone_assignment = line.split_whitespace().count() == 1 && first.contains('=');
    !line.is_empty() && !line.starts_with('#') && !SHELL_CONTROL_WORDS.contains(&first) && !lone_assignment
}

pub fn parse(text: &str) -> Vec<Line> {
    text.lines()
        .map(str::trim)
        .filter_map(|line| match line.strip_prefix(DISABLED_MARKER) {
            Some(command) => Some(Line { command: command.trim().to_owned(), enabled: false }),
            None => is_command(line).then(|| Line { command: line.to_owned(), enabled: true }),
        })
        .collect()
}

/// `text` with the line running `command` commented out or restored; `None` if no line matches.
pub fn with_enabled(text: &str, command: &str, enabled: bool) -> Option<String> {
    let mut found = false;
    let lines: Vec<String> = text
        .lines()
        .map(|line| {
            let trimmed = line.trim();
            let current = trimmed.strip_prefix(DISABLED_MARKER).map_or(trimmed, str::trim);
            if found || current != command || !(trimmed.starts_with(DISABLED_MARKER) || is_command(trimmed)) {
                return line.to_owned();
            }
            found = true;
            if enabled { command.to_owned() } else { format!("{DISABLED_MARKER}{command}") }
        })
        .collect();
    let trailing_newline = if text.ends_with('\n') { "\n" } else { "" };
    found.then(|| lines.join("\n") + trailing_newline)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCRIPT: &str = "# my session\nexport FOO=1\ntopbar &\n#[disabled] dock &\nif true; then\n  guake &\nfi\n";

    #[test]
    fn parses_commands_and_disabled_lines_only() {
        let lines = parse(SCRIPT);
        let summary: Vec<_> = lines.iter().map(|line| (line.command.as_str(), line.enabled)).collect();
        assert_eq!(summary, [("topbar &", true), ("dock &", false), ("guake &", true)]);
    }

    #[test]
    fn toggling_round_trips() {
        let disabled = with_enabled(SCRIPT, "topbar &", false).unwrap();
        assert!(disabled.contains("#[disabled] topbar &\n"));
        assert_eq!(with_enabled(&disabled, "topbar &", true).unwrap(), SCRIPT);
    }

    #[test]
    fn unknown_command_is_rejected() {
        assert_eq!(with_enabled(SCRIPT, "missing &", false), None);
    }
}
