//! User configuration under `$XDG_CONFIG_HOME/lowram-shell/`:
//! - `dock-favorites`: pinned favorites, one desktop-file id per line, `#` starts a comment.
//! - `dock.conf`: `icon-size = <px>` (default and range below); the dock grows with the icons.

use crate::theme::DEFAULT_ICON_SIZE;
use std::path::PathBuf;
use std::sync::OnceLock;

const MIN_ICON_SIZE: u32 = 24;
const MAX_ICON_SIZE: u32 = 128;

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

fn config_path(file_name: &str) -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
    Some(base.join("lowram-shell").join(file_name))
}

fn parse_icon_size(content: &str) -> Option<u32> {
    content.lines().find_map(|line| {
        let (key, value) = line.split('#').next()?.split_once('=')?;
        if key.trim() != "icon-size" {
            return None;
        }
        value.trim().parse::<u32>().ok()
    })
}

pub fn icon_size() -> u32 {
    static ICON_SIZE: OnceLock<u32> = OnceLock::new();
    *ICON_SIZE.get_or_init(|| {
        config_path("dock.conf")
            .and_then(|path| std::fs::read_to_string(path).ok())
            .and_then(|content| parse_icon_size(&content))
            .map_or(DEFAULT_ICON_SIZE, |size| size.clamp(MIN_ICON_SIZE, MAX_ICON_SIZE))
    })
}

pub fn favorites() -> Vec<String> {
    let configured = config_path("dock-favorites").and_then(|path| std::fs::read_to_string(path).ok());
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

/// Persists the pinned list (replaces the file; comments are not preserved).
pub fn save_favorites(ids: &[&str]) -> std::io::Result<()> {
    let path = config_path("dock-favorites").ok_or(std::io::ErrorKind::NotFound)?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, ids.join("\n") + "\n")
}
