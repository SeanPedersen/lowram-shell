//! XDG autostart `.desktop` files: system ones in `$XDG_CONFIG_DIRS/autostart`, user ones in
//! `~/.config/autostart` (a user file with the same name overrides the system file).
//! Toggling writes `Hidden=` into the user file, copying the system file first if needed.

use std::fs;
use std::path::{Path, PathBuf};

const DESKTOP_GROUP: &str = "[Desktop Entry]";
const HIDDEN_KEY: &str = "Hidden";
const GNOME_ENABLED_KEY: &str = "X-GNOME-Autostart-enabled";
const DEFAULT_CONFIG_DIRS: &str = "/etc/xdg";
const DESKTOP_SUFFIX: &str = ".desktop";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DesktopEntry {
    pub name: String,
    pub exec: String,
    pub comment: String,
    pub hidden: bool,
    pub gnome_enabled: Option<bool>,
    pub only_show_in: Vec<String>,
    pub not_show_in: Vec<String>,
}

impl DesktopEntry {
    pub fn enabled(&self) -> bool {
        !self.hidden && self.gnome_enabled != Some(false)
    }

    /// Whether the entry targets one of `desktops` (`XDG_CURRENT_DESKTOP`, case-insensitive).
    pub fn shown_in(&self, desktops: &[String]) -> bool {
        let listed = |list: &[String]| list.iter().any(|name| desktops.iter().any(|desktop| desktop.eq_ignore_ascii_case(name)));
        if !self.only_show_in.is_empty() && !listed(&self.only_show_in) {
            return false;
        }
        !listed(&self.not_show_in)
    }
}

fn split_list(value: &str) -> Vec<String> {
    value.split(';').filter(|item| !item.is_empty()).map(str::to_owned).collect()
}

/// Lines of the `[Desktop Entry]` group as `(key, value)`; other groups (actions) are skipped.
fn desktop_group_pairs(text: &str) -> impl Iterator<Item = (&str, &str)> {
    let mut in_group = false;
    text.lines().filter_map(move |line| {
        let line = line.trim();
        if line.starts_with('[') {
            in_group = line == DESKTOP_GROUP;
            return None;
        }
        line.split_once('=').filter(|_| in_group).map(|(key, value)| (key.trim(), value.trim()))
    })
}

pub fn parse(text: &str) -> DesktopEntry {
    let mut entry = DesktopEntry::default();
    for (key, value) in desktop_group_pairs(text) {
        match key {
            "Name" => entry.name = value.to_owned(),
            "Exec" => entry.exec = value.to_owned(),
            "Comment" => entry.comment = value.to_owned(),
            HIDDEN_KEY => entry.hidden = value == "true",
            GNOME_ENABLED_KEY => entry.gnome_enabled = Some(value == "true"),
            "OnlyShowIn" => entry.only_show_in = split_list(value),
            "NotShowIn" => entry.not_show_in = split_list(value),
            _ => {}
        }
    }
    entry
}

/// `text` with `Hidden=` (and `X-GNOME-Autostart-enabled=` when present) set for `enabled`.
pub fn with_enabled(text: &str, enabled: bool) -> String {
    let hidden_line = format!("{HIDDEN_KEY}={}", !enabled);
    let mut in_group = false;
    let mut wrote_hidden = false;
    let mut lines: Vec<String> = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_group = trimmed == DESKTOP_GROUP;
            lines.push(line.to_owned());
            if in_group && !wrote_hidden {
                lines.push(hidden_line.clone());
                wrote_hidden = true;
            }
            continue;
        }
        let key = trimmed.split_once('=').map(|(key, _)| key.trim());
        match key {
            Some(HIDDEN_KEY) if in_group => {}
            Some(GNOME_ENABLED_KEY) if in_group => lines.push(format!("{GNOME_ENABLED_KEY}={enabled}")),
            _ => lines.push(line.to_owned()),
        }
    }
    if !wrote_hidden {
        lines.splice(0..0, [DESKTOP_GROUP.to_owned(), hidden_line]);
    }
    lines.join("\n") + "\n"
}

pub fn user_dir() -> PathBuf {
    super::config_home().join("autostart")
}

pub fn system_dirs() -> Vec<PathBuf> {
    let dirs = std::env::var("XDG_CONFIG_DIRS").ok().filter(|dirs| !dirs.is_empty());
    dirs.as_deref().unwrap_or(DEFAULT_CONFIG_DIRS).split(':').map(|dir| Path::new(dir).join("autostart")).collect()
}

/// `.desktop` file names in `dir`, sorted.
pub fn desktop_files(dir: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dir) else { return Vec::new() };
    let mut names: Vec<String> = entries
        .flatten()
        .filter_map(|entry| entry.file_name().into_string().ok())
        .filter(|name| name.ends_with(DESKTOP_SUFFIX))
        .collect();
    names.sort();
    names
}

/// The file that decides `id`: the user override if present, else the first system file.
pub fn effective_path(id: &str) -> Option<PathBuf> {
    std::iter::once(user_dir()).chain(system_dirs()).map(|dir| dir.join(id)).find(|path| path.is_file())
}

pub fn set_enabled(id: &str, enabled: bool) -> Result<(), String> {
    let source = effective_path(id).ok_or_else(|| format!("{id} not found"))?;
    let text = fs::read_to_string(&source).map_err(|error| format!("{}: {error}", source.display()))?;
    let user_dir = user_dir();
    fs::create_dir_all(&user_dir).map_err(|error| format!("{}: {error}", user_dir.display()))?;
    let target = user_dir.join(id);
    fs::write(&target, with_enabled(&text, enabled)).map_err(|error| format!("{}: {error}", target.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "[Desktop Entry]\nName=Panel\nName[de]=Leiste\nExec=lxqt-panel\nOnlyShowIn=LXQt;\nX-GNOME-Autostart-enabled=true\n\n[Desktop Action new]\nExec=other\n";

    #[test]
    fn parses_desktop_group_only() {
        let entry = parse(FILE);
        assert_eq!((entry.name.as_str(), entry.exec.as_str()), ("Panel", "lxqt-panel"));
        assert_eq!(entry.only_show_in, ["LXQt"]);
        assert!(entry.enabled());
    }

    #[test]
    fn desktop_filter_is_case_insensitive() {
        let entry = parse(FILE);
        assert!(entry.shown_in(&["lxqt".to_owned()]));
        assert!(!entry.shown_in(&["labwc".to_owned(), "wlroots".to_owned()]));
    }

    #[test]
    fn disabling_sets_hidden_and_gnome_key() {
        let disabled = parse(&with_enabled(FILE, false));
        assert!(disabled.hidden && disabled.gnome_enabled == Some(false));
        let enabled = parse(&with_enabled(&with_enabled(FILE, false), true));
        assert!(enabled.enabled());
        assert_eq!(with_enabled(FILE, true).matches("Hidden=").count(), 1);
    }
}
