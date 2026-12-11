//! `~/.config/lowram-shell/lock.conf`. Defaults: lock after five idle minutes on battery, never
//! while plugged in, and always before suspend.

use std::path::PathBuf;
use std::time::Duration;

const KEY_IDLE_BATTERY: &str = "idle.battery-seconds";
const KEY_IDLE_AC: &str = "idle.ac-seconds";
const KEY_ON_SUSPEND: &str = "lock-on-suspend";

#[derive(Debug, PartialEq, Eq)]
pub struct Config {
    /// `None` = never lock on idle.
    pub idle_battery: Option<Duration>,
    pub idle_ac: Option<Duration>,
    pub on_suspend: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self { idle_battery: Some(Duration::from_secs(300)), idle_ac: None, on_suspend: true }
    }
}

impl Config {
    fn parse(content: &str) -> Self {
        let mut config = Self::default();
        for line in content.lines() {
            let Some((key, value)) = line.split('#').next().and_then(|body| body.split_once('=')) else { continue };
            let value = value.trim();
            let timeout = value.parse::<u64>().ok().map(|seconds| (seconds > 0).then(|| Duration::from_secs(seconds)));
            match (key.trim(), timeout) {
                (KEY_IDLE_BATTERY, Some(timeout)) => config.idle_battery = timeout,
                (KEY_IDLE_AC, Some(timeout)) => config.idle_ac = timeout,
                (KEY_ON_SUSPEND, _) => config.on_suspend = value != "no",
                _ => {}
            }
        }
        config
    }

    pub fn load() -> Self {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
            .and_then(|base| std::fs::read_to_string(base.join("lowram-shell/lock.conf")).ok())
            .map(|content| Self::parse(&content))
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_disables_and_garbage_keeps_the_default() {
        let config = Config::parse("idle.battery-seconds = 0\nidle.ac-seconds=600 # desk\nlock-on-suspend = no\n");
        assert_eq!(config, Config { idle_battery: None, idle_ac: Some(Duration::from_secs(600)), on_suspend: false });
        assert_eq!(Config::parse("idle.battery-seconds = soon"), Config::default());
    }
}
