//! Wi-Fi backend over nmcli: pure parsers plus thin command wrappers.
//! Passwords go through stdin (`nmcli --ask`), never argv.

use crate::cmd::{self, CONNECT_TIMEOUT, QUICK_TIMEOUT};

const NMCLI: &str = "nmcli";
const WIFI_CONNECTION_TYPE: &str = "802-11-wireless";
const SIGNAL_EXCELLENT: u32 = 75;
const SIGNAL_GOOD: u32 = 50;
const SIGNAL_OK: u32 = 25;

#[derive(Clone, Debug, PartialEq)]
pub struct Network {
    pub ssid: String,
    pub signal: u32,
    pub secured: bool,
    pub connected: bool,
    pub saved: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct WifiState {
    pub enabled: bool,
    pub networks: Vec<Network>,
}

impl Network {
    pub fn signal_icon(&self) -> &'static str {
        match self.signal {
            SIGNAL_EXCELLENT.. => "network-wireless-signal-excellent-symbolic",
            SIGNAL_GOOD.. => "network-wireless-signal-good-symbolic",
            SIGNAL_OK.. => "network-wireless-signal-ok-symbolic",
            _ => "network-wireless-signal-weak-symbolic",
        }
    }
}

/// Splits a terse nmcli line on unescaped colons, resolving `\:` and `\\`.
pub fn split_terse(line: &str) -> Vec<String> {
    let mut fields = vec![String::new()];
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                if let (Some(escaped), Some(field)) = (chars.next(), fields.last_mut()) {
                    field.push(escaped);
                }
            }
            ':' => fields.push(String::new()),
            _ => fields.last_mut().expect("fields is never empty").push(c),
        }
    }
    fields
}

/// Input: `IN-USE:SSID:SIGNAL:SECURITY` lines. Keeps the strongest entry per SSID,
/// connected first, then by signal.
pub fn parse_networks(output: &str, saved: &[String]) -> Vec<Network> {
    let mut networks: Vec<Network> = Vec::new();
    for fields in output.lines().map(split_terse) {
        let [in_use, ssid, signal, security] = fields.as_slice() else { continue };
        if ssid.is_empty() {
            continue;
        }
        let candidate = Network {
            ssid: ssid.clone(),
            signal: signal.parse().unwrap_or(0),
            secured: !security.trim().is_empty() && security != "--",
            connected: in_use == "*",
            saved: saved.contains(ssid),
        };
        match networks.iter_mut().find(|n| n.ssid == candidate.ssid) {
            Some(existing) if existing.connected => {}
            Some(existing) if candidate.connected || candidate.signal > existing.signal => *existing = candidate,
            Some(_) => {}
            None => networks.push(candidate),
        }
    }
    networks.sort_by(|a, b| b.connected.cmp(&a.connected).then(b.signal.cmp(&a.signal)));
    networks
}

/// Input: `NAME:TYPE` lines; returns the names of Wi-Fi profiles.
pub fn parse_saved(output: &str) -> Vec<String> {
    output
        .lines()
        .map(split_terse)
        .filter_map(|fields| match fields.as_slice() {
            [name, kind] if kind == WIFI_CONNECTION_TYPE => Some(name.clone()),
            _ => None,
        })
        .collect()
}

pub fn read_state() -> WifiState {
    let enabled = cmd::read(NMCLI, &["radio", "wifi"]).trim() == "enabled";
    if !enabled {
        return WifiState { enabled, networks: Vec::new() };
    }
    let saved = parse_saved(&cmd::read(NMCLI, &["-t", "-f", "NAME,TYPE", "connection", "show"]));
    let listing = cmd::read(NMCLI, &["-t", "-f", "IN-USE,SSID,SIGNAL,SECURITY", "device", "wifi", "list", "--rescan", "no"]);
    WifiState { enabled, networks: parse_networks(&listing, &saved) }
}

pub fn rescan() {
    cmd::run(NMCLI, &["device", "wifi", "rescan"], None, QUICK_TIMEOUT);
}

pub fn set_enabled(enabled: bool) {
    cmd::run(NMCLI, &["radio", "wifi", if enabled { "on" } else { "off" }], None, QUICK_TIMEOUT);
}

fn first_line(text: &str) -> String {
    text.lines().find(|line| !line.trim().is_empty()).unwrap_or("Failed").trim().to_owned()
}

fn outcome(output: cmd::Output) -> Result<(), String> {
    if output.success { Ok(()) } else { Err(first_line(&output.text)) }
}

/// Saved networks reuse their profile; others are created, using `password` if given.
pub fn connect(network: &Network, password: Option<&str>) -> Result<(), String> {
    if network.saved && password.is_none() {
        return outcome(cmd::run(NMCLI, &["connection", "up", "id", &network.ssid], None, CONNECT_TIMEOUT));
    }
    let args = ["--ask", "device", "wifi", "connect", &network.ssid];
    outcome(cmd::run(NMCLI, &args, password, CONNECT_TIMEOUT))
}

pub fn disconnect(ssid: &str) -> Result<(), String> {
    outcome(cmd::run(NMCLI, &["connection", "down", "id", ssid], None, QUICK_TIMEOUT))
}

pub fn forget(ssid: &str) -> Result<(), String> {
    outcome(cmd::run(NMCLI, &["connection", "delete", "id", ssid], None, QUICK_TIMEOUT))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_escaped_colons() {
        assert_eq!(split_terse(r"*:My\:Net:80:WPA2"), ["*", "My:Net", "80", "WPA2"]);
    }

    #[test]
    fn dedupes_by_ssid_and_keeps_connected_first() {
        let listing = " :Cafe:30:WPA2\n*:Home:60:WPA2\n :Home:90:WPA2\n ::50:WPA2\n :Open:70:\n";
        let networks = parse_networks(listing, &["Cafe".to_owned()]);
        let names: Vec<_> = networks.iter().map(|n| n.ssid.as_str()).collect();
        assert_eq!(names, ["Home", "Open", "Cafe"]);
        assert!(networks[0].connected && networks[0].signal == 60);
        assert!(!networks[1].secured);
        assert!(networks[2].saved);
    }

    #[test]
    fn picks_wifi_profiles_only() {
        assert_eq!(parse_saved("Home:802-11-wireless\nvpn:tun\nlo:loopback\n"), ["Home"]);
    }
}
