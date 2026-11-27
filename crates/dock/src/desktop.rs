//! Freedesktop `.desktop` entry lookup: index of application files and a minimal parser.

use std::path::{Path, PathBuf};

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

/// Drops `%u`-style field codes; the result is run through `sh -c`.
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
    cleaned.trim().to_owned()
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
        let mut files = Vec::new();
        for dir in application_dirs() {
            let Ok(listing) = std::fs::read_dir(&dir) else { continue };
            for item in listing.flatten() {
                let path = item.path();
                if path.extension().is_some_and(|ext| ext == "desktop") {
                    let stem = path.file_stem().map(|s| s.to_string_lossy().to_lowercase());
                    files.extend(stem.map(|stem| (stem, path.clone())));
                }
            }
        }
        Self { files }
    }

    /// Finds an entry by file name (case-insensitive); the first directory in the search order wins.
    pub fn by_id(&self, id: &str) -> Option<DesktopEntry> {
        let wanted = id.trim_end_matches(".desktop").to_lowercase();
        let (_, path) = self.files.iter().find(|(stem, _)| *stem == wanted)?;
        parse(path)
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
