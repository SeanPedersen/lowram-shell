//! Pinned favorites: built-in defaults, overridable by `$XDG_CONFIG_HOME/lowram-shell/dock-favorites`
//! (one desktop-file id per line, `#` starts a comment).

use std::path::PathBuf;

const DEFAULT_FAVORITES: [&str; 13] = [
    "org.kde.dolphin",
    "org.keepassxc.KeePassXC",
    "brumm",
    "signal",
    "zapfast",
    "org.telegram.desktop",
    "chromium",
    "librewolf",
    "com.microsoft.VSCode",
    "marko",
    "Digger-Solo",
    "Spotify",
    "io.missioncenter.MissionCenter",
];

fn config_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
    Some(base.join("lowram-shell").join("dock-favorites"))
}

pub fn favorites() -> Vec<String> {
    let configured = config_path().and_then(|path| std::fs::read_to_string(path).ok());
    let Some(content) = configured else {
        return DEFAULT_FAVORITES.iter().map(|id| id.to_string()).collect();
    };
    content
        .lines()
        .map(|line| line.split('#').next().unwrap_or("").trim())
        .filter(|line| !line.is_empty())
        .map(str::to_owned)
        .collect()
}
