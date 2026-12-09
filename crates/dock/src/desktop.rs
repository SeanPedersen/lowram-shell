//! Freedesktop `.desktop` entry lookup: index of application files and a minimal parser.

use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Clone, Debug, Default)]
pub struct DesktopEntry {
    pub stem: String,
    pub name: String,
    pub icon: Option<String>,
    pub exec: Option<String>,
    pub wm_class: Option<String>,
}

pub struct DesktopIndex {
    files: Vec<(String, PathBuf)>,
    /// Modification time per application dir at scan time; installs and removals change it.
    dir_stamps: Vec<Option<SystemTime>>,
}

fn modification_times(dirs: &[PathBuf]) -> Vec<Option<SystemTime>> {
    dirs.iter().map(|dir| std::fs::metadata(dir).and_then(|meta| meta.modified()).ok()).collect()
}

fn application_dirs() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let data_home = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .or_else(|| home.map(|h| h.join(".local/share")));
    let data_dirs = std::env::var("XDG_DATA_DIRS").unwrap_or_else(|_| "/usr/local/share:/usr/share".to_owned());
    let mut dirs: Vec<PathBuf> = data_home.into_iter().collect();
    dirs.extend(data_dirs.split(':').filter(|dir| !dir.is_empty()).map(PathBuf::from));
    dirs.push(PathBuf::from("/var/lib/flatpak/exports/share"));
    dirs.into_iter().map(|dir| dir.join("applications")).collect()
}

const END_OF_OPTIONS: &str = "--";

/// Drops `%u`-style field codes; the result is run through `sh -c`.
/// An end-of-options `--` left dangling by a removed code (`app -- %U`) is dropped too, since some
/// apps reject it when no argument follows.
fn clean_exec(exec: &str) -> String {
    let mut cleaned = String::with_capacity(exec.len());
    let mut chars = exec.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '%' {
            cleaned.push(ch);
            continue;
        }
        match chars.next() {
            Some('%') => cleaned.push('%'),
            _ => {}
        }
    }
    let cleaned = cleaned.trim();
    let without_dangling = cleaned.strip_suffix(END_OF_OPTIONS).filter(|rest| rest.ends_with(char::is_whitespace));
    without_dangling.unwrap_or(cleaned).trim_end().to_owned()
}

#[cfg(test)]
mod tests {
    use super::{DesktopIndex, clean_exec};
    use std::path::PathBuf;

    fn index_of(stems: &[&str]) -> DesktopIndex {
        let files = stems.iter().map(|stem| (stem.to_lowercase(), PathBuf::from(format!("/nonexistent/{stem}.desktop")))).collect();
        DesktopIndex { files, dir_stamps: Vec::new() }
    }

    #[test]
    fn id_ending_in_desktop_is_matched_as_given() {
        let index = index_of(&["org.telegram.desktop", "org.telegram"]);
        let found = index.path_by_id("org.telegram.desktop");
        assert_eq!(found, Some(&PathBuf::from("/nonexistent/org.telegram.desktop.desktop")));
    }

    #[test]
    fn desktop_suffix_on_the_id_is_stripped_when_needed() {
        let index = index_of(&["signal"]);
        assert_eq!(index.path_by_id("Signal.desktop"), Some(&PathBuf::from("/nonexistent/signal.desktop")));
        assert_eq!(index.path_by_id("missing"), None);
    }

    #[test]
    fn dangling_end_of_options_is_dropped() {
        assert_eq!(clean_exec("Telegram -- %U"), "Telegram");
    }

    #[test]
    fn field_codes_and_plain_commands_are_kept_sane() {
        assert_eq!(clean_exec("chromium %U"), "chromium");
        assert_eq!(clean_exec("app --flag 100%%"), "app --flag 100%");
        assert_eq!(clean_exec("app -- keep"), "app -- keep");
    }
}

pub fn parse(path: &Path) -> Option<DesktopEntry> {
    let content = std::fs::read_to_string(path).ok()?;
    let mut entry = DesktopEntry {
        stem: path.file_stem()?.to_string_lossy().into_owned(),
        ..Default::default()
    };
    let mut in_main_section = false;
    for line in content.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            in_main_section = line == "[Desktop Entry]";
            continue;
        }
        if !in_main_section {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else { continue };
        match key {
            "Name" => entry.name = value.to_owned(),
            "Icon" => entry.icon = Some(value.to_owned()),
            "Exec" => entry.exec = Some(clean_exec(value)),
            "StartupWMClass" => entry.wm_class = Some(value.to_owned()),
            _ => {}
        }
    }
    Some(entry)
}

impl DesktopIndex {
    pub fn scan() -> Self {
        let dirs = application_dirs();
        let dir_stamps = modification_times(&dirs);
        let mut files = Vec::new();
        for dir in dirs {
            let Ok(listing) = std::fs::read_dir(&dir) else { continue };
            for item in listing.flatten() {
                let path = item.path();
                if path.extension().is_some_and(|ext| ext == "desktop") {
                    let stem = path.file_stem().map(|s| s.to_string_lossy().to_lowercase());
                    files.extend(stem.map(|stem| (stem, path.clone())));
                }
            }
        }
        Self { files, dir_stamps }
    }

    /// Rescans if apps were installed or removed since the last scan; true when it did.
    pub fn refresh(&mut self) -> bool {
        if modification_times(&application_dirs()) == self.dir_stamps {
            return false;
        }
        *self = Self::scan();
        true
    }

    /// Finds an entry by file name (case-insensitive); the first directory in the search order wins.
    /// The id may carry a `.desktop` suffix, but it can also be part of the name itself
    /// (`org.telegram.desktop.desktop`), so the id as given is tried before the stripped one.
    pub fn by_id(&self, id: &str) -> Option<DesktopEntry> {
        parse(self.path_by_id(id)?)
    }

    fn path_by_id(&self, id: &str) -> Option<&PathBuf> {
        let given = id.to_lowercase();
        let stripped = given.strip_suffix(".desktop");
        let mut candidates = std::iter::once(given.as_str()).chain(stripped);
        candidates.find_map(|wanted| self.files.iter().find(|(stem, _)| stem == wanted).map(|(_, path)| path))
    }

    /// Finds an entry whose `StartupWMClass` (or file name) matches a window's app id.
    pub fn by_window_class(&self, app_id: &str) -> Option<DesktopEntry> {
        if let Some(entry) = self.by_id(app_id) {
            return Some(entry);
        }
        let wanted = app_id.to_lowercase();
        self.files
            .iter()
            .filter_map(|(_, path)| parse(path))
            .find(|entry| entry.wm_class.as_ref().is_some_and(|class| class.to_lowercase() == wanted))
    }
}
