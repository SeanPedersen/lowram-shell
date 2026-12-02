//! Per-profile lid-switch inhibitor policy and D-Bus proxies.
//!
//! Reads `$XDG_CONFIG_HOME/lowram-shell/power.conf` and reconciles a `systemd-logind`
//! `handle-lid-switch` block inhibitor whenever the active power profile is configured to stay awake.

use std::path::PathBuf;
use zbus::{OwnedFd, proxy};

const CONFIG_DIR_NAME: &str = "lowram-shell";
const CONFIG_FILE_NAME: &str = "power.conf";
const KEY_PERFORMANCE_LID: &str = "performance.lid-close";
const KEY_POWER_SAVER_LID: &str = "power-saver.lid-close";

const INHIBIT_WHAT: &str = "handle-lid-switch";
const INHIBIT_WHO: &str = "lowram-shell";
const INHIBIT_WHY: &str = "Active power profile stays awake on lid close";
const INHIBIT_MODE: &str = "block";

#[proxy(
    interface = "org.freedesktop.UPower.PowerProfiles",
    default_service = "org.freedesktop.UPower.PowerProfiles",
    default_path = "/org/freedesktop/UPower/PowerProfiles"
)]
pub trait PowerProfiles {
    #[zbus(property)]
    fn active_profile(&self) -> zbus::Result<String>;
}

#[proxy(
    interface = "org.freedesktop.login1.Manager",
    default_service = "org.freedesktop.login1",
    default_path = "/org/freedesktop/login1"
)]
pub trait LoginManager {
    fn inhibit(&self, what: &str, who: &str, why: &str, mode: &str) -> zbus::Result<OwnedFd>;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LidPolicy {
    pub performance_stay_awake: bool,
    pub power_saver_stay_awake: bool,
}

impl Default for LidPolicy {
    fn default() -> Self {
        Self { performance_stay_awake: true, power_saver_stay_awake: false }
    }
}

impl LidPolicy {
    pub fn parse(content: &str) -> Self {
        let mut policy = Self::default();
        for line in content.lines() {
            let Some((key, value)) = line.split('#').next().and_then(|body| body.split_once('=')) else {
                continue;
            };
            let stay_awake = match value.trim() {
                "ignore" => true,
                "suspend" => false,
                _ => continue,
            };
            match key.trim() {
                KEY_PERFORMANCE_LID => policy.performance_stay_awake = stay_awake,
                KEY_POWER_SAVER_LID => policy.power_saver_stay_awake = stay_awake,
                _ => {}
            }
        }
        policy
    }

    pub fn should_inhibit(self, active_profile: &str) -> bool {
        match active_profile {
            "performance" => self.performance_stay_awake,
            "power-saver" => self.power_saver_stay_awake,
            _ => false,
        }
    }
}

pub fn config_dir() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
    Some(base.join(CONFIG_DIR_NAME))
}

pub fn read_policy() -> LidPolicy {
    config_dir()
        .map(|dir| dir.join(CONFIG_FILE_NAME))
        .and_then(|path| std::fs::read_to_string(path).ok())
        .map(|content| LidPolicy::parse(&content))
        .unwrap_or_default()
}

pub async fn reconcile(login: &LoginManagerProxy<'_>, held_lock: &mut Option<OwnedFd>, want_inhibit: bool) {
    match (want_inhibit, held_lock.is_some()) {
        (true, false) => match login.inhibit(INHIBIT_WHAT, INHIBIT_WHO, INHIBIT_WHY, INHIBIT_MODE).await {
            Ok(fd) => *held_lock = Some(fd),
            Err(error) => eprintln!("topbar: lid-switch inhibitor failed: {error}"),
        },
        (false, true) => {
            *held_lock = None;
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_inhibits_only_performance() {
        let policy = LidPolicy::default();
        assert!(policy.should_inhibit("performance"));
        assert!(!policy.should_inhibit("power-saver"));
        assert!(!policy.should_inhibit("balanced"));
    }

    #[test]
    fn parses_per_profile_lid_policy() {
        let policy = LidPolicy::parse("performance.lid-close = suspend\npower-saver.lid-close = ignore\n");
        assert!(!policy.should_inhibit("performance"));
        assert!(policy.should_inhibit("power-saver"));
    }
}
