//! Power profile state and per-profile lid-close configuration.
//!
//! Stores user preferences in `$XDG_CONFIG_HOME/lowram-shell/power.conf` (defaulting to
//! `~/.config/lowram-shell/power.conf`) and switches active profiles via `powerprofilesctl`.
//! Enforcement of per-profile lid-close behavior happens in `topbar` via a `systemd-logind`
//! `handle-lid-switch` session inhibitor.

use crate::cmd::{self, QUICK_TIMEOUT};
use std::path::{Path, PathBuf};

const CONFIG_DIR_NAME: &str = "lowram-shell";
const CONFIG_FILE_NAME: &str = "power.conf";
const LOGIND_CONF: &str = "/etc/systemd/logind.conf";
const LOGIND_DROPIN_DIR: &str = "/etc/systemd/logind.conf.d";
const KEY_PERFORMANCE_LID: &str = "performance.lid-close";
const KEY_POWER_SAVER_LID: &str = "power-saver.lid-close";
const LOGIND_AC_LID_KEY: &str = "HandleLidSwitchExternalPower";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerProfile {
    Performance,
    PowerSaver,
}

pub const MANAGED_PROFILES: [PowerProfile; 2] = [PowerProfile::Performance, PowerProfile::PowerSaver];

impl PowerProfile {
    pub fn id(self) -> &'static str {
        match self {
            Self::Performance => "performance",
            Self::PowerSaver => "power-saver",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Performance => "Performance",
            Self::PowerSaver => "Power Saver",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Self::Performance => "power-profile-performance-symbolic",
            Self::PowerSaver => "power-profile-power-saver-symbolic",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LidAction {
    Ignore,
    Suspend,
}

impl LidAction {
    pub fn stays_awake(self) -> bool {
        self == Self::Ignore
    }

    pub fn from_stays_awake(stay_awake: bool) -> Self {
        if stay_awake { Self::Ignore } else { Self::Suspend }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Ignore => "ignore",
            Self::Suspend => "suspend",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim() {
            "ignore" => Some(Self::Ignore),
            "suspend" => Some(Self::Suspend),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PowerConfig {
    pub performance_lid: LidAction,
    pub power_saver_lid: LidAction,
}

impl Default for PowerConfig {
    fn default() -> Self {
        Self { performance_lid: LidAction::Ignore, power_saver_lid: LidAction::Suspend }
    }
}

impl PowerConfig {
    pub fn lid_action(self, profile: PowerProfile) -> LidAction {
        match profile {
            PowerProfile::Performance => self.performance_lid,
            PowerProfile::PowerSaver => self.power_saver_lid,
        }
    }

    pub fn set_lid_action(&mut self, profile: PowerProfile, action: LidAction) {
        match profile {
            PowerProfile::Performance => self.performance_lid = action,
            PowerProfile::PowerSaver => self.power_saver_lid = action,
        }
    }

    pub fn parse(content: &str) -> Self {
        let mut config = Self::default();
        for line in content.lines() {
            let Some((key, value)) = line.split('#').next().and_then(|body| body.split_once('=')) else {
                continue;
            };
            let Some(action) = LidAction::parse(value) else { continue };
            match key.trim() {
                KEY_PERFORMANCE_LID => config.performance_lid = action,
                KEY_POWER_SAVER_LID => config.power_saver_lid = action,
                _ => {}
            }
        }
        config
    }

    pub fn format(self) -> String {
        format!(
            "# Per-profile lid-close actions: ignore (stay active) or suspend\n\
             {KEY_PERFORMANCE_LID} = {}\n\
             {KEY_POWER_SAVER_LID} = {}\n",
            self.performance_lid.as_str(),
            self.power_saver_lid.as_str(),
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PowerState {
    pub active_profile: String,
    pub config: PowerConfig,
    /// True when systemd-logind itself ignores lid close on external power.
    pub ac_lid_ignored_by_logind: bool,
}

impl PowerState {
    pub fn is_active(&self, profile: PowerProfile) -> bool {
        self.active_profile == profile.id()
    }
}

pub fn config_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
    Some(base.join(CONFIG_DIR_NAME).join(CONFIG_FILE_NAME))
}

pub fn read_config() -> PowerConfig {
    config_path()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .map(|content| PowerConfig::parse(&content))
        .unwrap_or_default()
}

pub fn write_config(config: PowerConfig) -> Result<(), String> {
    let path = config_path().ok_or_else(|| "HOME is not set".to_owned())?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    std::fs::write(&path, config.format()).map_err(|error| error.to_string())
}

pub fn read_state() -> PowerState {
    let active_profile = cmd::read("powerprofilesctl", &["get"]).trim().to_owned();
    let config = read_config();
    let ac_lid_ignored_by_logind = read_logind_ac_ignored();
    PowerState { active_profile, config, ac_lid_ignored_by_logind }
}

pub fn set_active_profile(profile: PowerProfile) -> Result<(), String> {
    let output = cmd::run("powerprofilesctl", &["set", profile.id()], None, QUICK_TIMEOUT);
    if output.success {
        return Ok(());
    }
    let detail = output.text.trim();
    Err(if detail.is_empty() { format!("Could not switch to {}", profile.label()) } else { detail.to_owned() })
}

pub fn set_lid_action(profile: PowerProfile, stay_awake: bool) -> Result<(), String> {
    let mut config = read_config();
    config.set_lid_action(profile, LidAction::from_stays_awake(stay_awake));
    write_config(config)
}

/// Checks `/etc/systemd/logind.conf` and `/etc/systemd/logind.conf.d/*.conf` for an AC lid override.
fn read_logind_ac_ignored() -> bool {
    let mut files = vec![PathBuf::from(LOGIND_CONF)];
    if let Ok(entries) = std::fs::read_dir(LOGIND_DROPIN_DIR) {
        let mut dropins: Vec<PathBuf> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("conf"))
            .collect();
        dropins.sort();
        files.extend(dropins);
    }
    let contents: Vec<String> = files.iter().filter_map(|path| read_optional_file(path)).collect();
    let refs: Vec<&str> = contents.iter().map(String::as_str).collect();
    parse_logind_ac_ignored(&refs)
}

fn read_optional_file(path: &Path) -> Option<String> {
    std::fs::read_to_string(path).ok()
}

/// Last non-comment `HandleLidSwitchExternalPower=` wins across base file and sorted drop-ins.
fn parse_logind_ac_ignored(contents: &[&str]) -> bool {
    let mut value: Option<&str> = None;
    for text in contents {
        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with('#') || trimmed.starts_with(';') {
                continue;
            }
            let Some((key, raw)) = trimmed.split_once('=') else { continue };
            if key.trim() == LOGIND_AC_LID_KEY {
                value = Some(raw.trim());
            }
        }
    }
    value == Some("ignore")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_keep_performance_awake_and_suspend_power_saver() {
        let config = PowerConfig::parse("");
        assert_eq!(config.lid_action(PowerProfile::Performance), LidAction::Ignore);
        assert_eq!(config.lid_action(PowerProfile::PowerSaver), LidAction::Suspend);
    }

    #[test]
    fn round_trips_config_format() {
        let mut config = PowerConfig::default();
        config.set_lid_action(PowerProfile::Performance, LidAction::Suspend);
        config.set_lid_action(PowerProfile::PowerSaver, LidAction::Ignore);
        assert_eq!(PowerConfig::parse(&config.format()), config);
    }

    #[test]
    fn ignores_comments_and_unknown_values() {
        let text = "# comment\nperformance.lid-close = bogus\npower-saver.lid-close = ignore # inline\n";
        let config = PowerConfig::parse(text);
        assert_eq!(config.performance_lid, LidAction::Ignore);
        assert_eq!(config.power_saver_lid, LidAction::Ignore);
    }

    #[test]
    fn logind_dropin_overrides_base_file() {
        let base = "[Login]\n#HandleLidSwitchExternalPower=suspend\n";
        let dropin = "[Login]\nHandleLidSwitchExternalPower=ignore\n";
        assert!(!parse_logind_ac_ignored(&[base]));
        assert!(parse_logind_ac_ignored(&[base, dropin]));
        assert!(!parse_logind_ac_ignored(&[base, dropin, "HandleLidSwitchExternalPower=suspend\n"]));
    }
}
