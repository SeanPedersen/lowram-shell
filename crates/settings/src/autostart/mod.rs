//! Everything that starts with the session, from the three places a labwc session can start
//! things: the labwc autostart script, systemd user units and XDG autostart `.desktop` files
//! (the latter only run when the session activates `xdg-desktop-autostart.target` or runs `dex`).
//! Reading is one `/proc` scan plus two `systemctl` calls; toggles write the owning config.

mod labwc;
mod process;
mod systemd;
mod xdg;

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

/// Programs that run XDG autostart files when started from the labwc script.
const XDG_AUTOSTART_RUNNERS: [&str; 2] = ["dex", "xdg-autostart"];
const SYSTEMD_USER_DIR: &str = "systemd/user";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Labwc,
    Systemd,
    Xdg,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub source: Source,
    /// Labwc: the command line; systemd: unit name; XDG: `.desktop` file name.
    pub id: String,
    pub name: String,
    pub command: String,
    pub description: String,
    /// File that controls the entry (empty when systemd owns it).
    pub path: String,
    pub enabled: bool,
    pub running: bool,
    /// systemd `ACTIVE (SUB)`, empty for other sources.
    pub unit_state: String,
    /// XDG `OnlyShowIn` / `NotShowIn` restriction, when it excludes the current desktop.
    pub desktop_restriction: Option<String>,
    /// systemd: unit file lives in `~/.config/systemd/user` (shown even while disabled).
    pub user_defined: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct AutostartState {
    pub entries: Vec<Entry>,
    /// Whether this session runs the XDG autostart files at all.
    pub xdg_active: bool,
}

pub(crate) fn config_home() -> PathBuf {
    if let Some(dir) = std::env::var_os("XDG_CONFIG_HOME").filter(|dir| !dir.is_empty()) {
        return PathBuf::from(dir);
    }
    home().join(".config")
}

fn home() -> PathBuf {
    std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default()
}

/// `path` with the home directory shortened to `~`.
fn display_path(path: &Path) -> String {
    let home = home();
    match path.strip_prefix(&home) {
        Ok(rest) if !home.as_os_str().is_empty() => format!("~/{}", rest.display()),
        _ => path.display().to_string(),
    }
}

/// Command line with home-directory paths shortened to `~`.
fn display_command(command: &str) -> String {
    let home = home();
    let home = home.to_string_lossy();
    if home.is_empty() {
        return command.to_owned();
    }
    command.replace(home.as_ref(), "~")
}

fn is_running(command: &str, running: &HashSet<String>) -> bool {
    process::program_name(command).is_some_and(|program| running.contains(&program))
}

fn labwc_entries(running: &HashSet<String>) -> Vec<Entry> {
    let path = labwc::path();
    let text = fs::read_to_string(&path).unwrap_or_default();
    labwc::parse(&text)
        .into_iter()
        .map(|line| Entry {
            source: Source::Labwc,
            name: process::program_name(&line.command).unwrap_or_else(|| line.command.clone()),
            command: display_command(line.command.trim_end_matches('&').trim_end()),
            running: is_running(&line.command, running),
            id: line.command,
            description: String::new(),
            path: display_path(&path),
            enabled: line.enabled,
            unit_state: String::new(),
            desktop_restriction: None,
            user_defined: true,
        })
        .collect()
}

fn systemd_entries() -> (Vec<Entry>, bool) {
    let units = systemd::read_units();
    let user_dir = config_home().join(SYSTEMD_USER_DIR);
    let entries = systemd::read_unit_files()
        .into_iter()
        .map(|file| {
            let status = units.get(&file.name).cloned().unwrap_or_default();
            let user_path = user_dir.join(&file.name);
            let user_defined = user_path.is_file();
            let unit_state = match (status.active.as_str(), status.sub.as_str()) {
                ("", _) => "inactive".to_owned(),
                (active, sub) if sub.is_empty() || sub == active => active.to_owned(),
                (active, sub) => format!("{active} ({sub})"),
            };
            Entry {
                source: Source::Systemd,
                name: file.name.clone(),
                command: file.name.clone(),
                description: if status.description == file.name { String::new() } else { status.description },
                path: if user_defined { display_path(&user_path) } else { String::new() },
                enabled: file.enabled,
                running: status.active == "active",
                unit_state,
                desktop_restriction: None,
                user_defined,
                id: file.name,
            }
        })
        .collect();
    let target_active = units.get(systemd::XDG_AUTOSTART_TARGET).is_some_and(|status| status.active == "active");
    (entries, target_active)
}

fn current_desktops() -> Vec<String> {
    let value = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
    value.split(':').filter(|name| !name.is_empty()).map(str::to_owned).collect()
}

fn desktop_restriction(entry: &xdg::DesktopEntry, desktops: &[String]) -> Option<String> {
    if entry.shown_in(desktops) {
        return None;
    }
    if !entry.only_show_in.is_empty() {
        return Some(format!("Only in {}", entry.only_show_in.join(", ")));
    }
    Some(format!("Not in {}", entry.not_show_in.join(", ")))
}

fn xdg_entries(running: &HashSet<String>) -> Vec<Entry> {
    let desktops = current_desktops();
    let mut ids: Vec<String> = std::iter::once(xdg::user_dir()).chain(xdg::system_dirs()).flat_map(|dir| xdg::desktop_files(&dir)).collect();
    ids.sort();
    ids.dedup();
    ids.into_iter()
        .filter_map(|id| {
            let path = xdg::effective_path(&id)?;
            let desktop = xdg::parse(&fs::read_to_string(&path).ok()?);
            let name = if desktop.name.is_empty() { id.trim_end_matches(".desktop").to_owned() } else { desktop.name.clone() };
            Some(Entry {
                source: Source::Xdg,
                name,
                running: is_running(&desktop.exec, running),
                command: display_command(&desktop.exec),
                description: desktop.comment.clone(),
                path: display_path(&path),
                enabled: desktop.enabled(),
                unit_state: String::new(),
                desktop_restriction: desktop_restriction(&desktop, &desktops),
                user_defined: path.starts_with(xdg::user_dir()),
                id,
            })
        })
        .collect()
}

pub fn read_state() -> AutostartState {
    let running = process::running_programs();
    let labwc = labwc_entries(&running);
    let (systemd, xdg_target_active) = systemd_entries();
    let labwc_runs_xdg = labwc.iter().any(|entry| entry.enabled && XDG_AUTOSTART_RUNNERS.contains(&entry.name.as_str()));
    let mut entries = labwc;
    entries.extend(systemd);
    entries.extend(xdg_entries(&running));
    AutostartState { entries, xdg_active: xdg_target_active || labwc_runs_xdg }
}

pub fn set_enabled(source: Source, id: &str, enabled: bool) -> Result<(), String> {
    match source {
        Source::Systemd => systemd::set_enabled(id, enabled),
        Source::Xdg => xdg::set_enabled(id, enabled),
        Source::Labwc => {
            let path = labwc::path();
            let text = fs::read_to_string(&path).map_err(|error| format!("{}: {error}", path.display()))?;
            let updated = labwc::with_enabled(&text, id, enabled).ok_or("command no longer in the labwc autostart file")?;
            fs::write(&path, updated).map_err(|error| format!("{}: {error}", path.display()))
        }
    }
}

pub fn start_unit(unit: &str) -> Result<(), String> {
    systemd::start(unit)
}

pub fn stop_unit(unit: &str) -> Result<(), String> {
    systemd::stop(unit)
}
