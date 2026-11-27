//! Wi-Fi backend over nmcli: pure parsers plus thin command wrappers.
//! Passwords go through stdin (`nmcli --ask`), never argv.

use crate::cmd::{self, CONNECT_TIMEOUT, QUICK_TIMEOUT};

const NMCLI: &str = "nmcli";
const WIFI_CONNECTION_TYPE: &str = "802-11-wireless";
const SIGNAL_EXCELLENT: u32 = 75;
const SIGNAL_GOOD: u32 = 50;
const SIGNAL_OK: u32 = 25;

const BAND_5_GHZ_FROM_MHZ: u32 = 4900;
const BAND_6_GHZ_FROM_MHZ: u32 = 5925;
const OPEN_SECURITY_MARKER: &str = "--";

/// Runtime IPv4 configuration of the active connection.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LinkInfo {
    pub address: String,
    pub gateway: String,
    pub dns: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Network {
    pub ssid: String,
    pub signal: u32,
    pub secured: bool,
    pub connected: bool,
    pub saved: bool,
    /// Raw nmcli security flags, e.g. `WPA1 WPA2`; empty for open networks.
    pub security: String,
    pub bssid: String,
    pub channel: String,
    pub frequency_mhz: u32,
    pub rate: String,
    pub autoconnect: bool,
    pub link: Option<LinkInfo>,
}

/// A saved Wi-Fi profile.
#[derive(Clone, Debug, PartialEq)]
pub struct Profile {
    pub name: String,
    pub autoconnect: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct WifiState {
    pub enabled: bool,
    pub networks: Vec<Network>,
}

impl Network {
    pub fn security_label(&self) -> &str {
        if self.secured { &self.security } else { "None (open)" }
    }

    /// Strongest protocol only, e.g. `WPA2 Enterprise`; the full flags go in the details.
    pub fn security_short(&self) -> String {
        let base = ["WPA3", "WPA2", "WPA", "WEP"].into_iter().find(|protocol| self.security.contains(protocol));
        match (base, self.security.contains("802.1X")) {
            (Some(base), true) => format!("{base} Enterprise"),
            (Some(base), false) => base.to_owned(),
            (None, true) => "Enterprise".to_owned(),
            (None, false) => self.security.clone(),
        }
    }

    /// Personal (PSK/SAE) profiles hold a key we can show; 802.1X ones do not.
    pub fn has_stored_password(&self) -> bool {
        self.saved && self.secured && !self.security.contains("802.1X")
    }

    pub fn band(&self) -> Option<&'static str> {
        match self.frequency_mhz {
            0 => None,
            BAND_6_GHZ_FROM_MHZ.. => Some("6 GHz"),
            BAND_5_GHZ_FROM_MHZ.. => Some("5 GHz"),
            _ => Some("2.4 GHz"),
        }
    }

    pub fn signal_quality(&self) -> &'static str {
        match self.signal {
            SIGNAL_EXCELLENT.. => "Excellent",
            SIGNAL_GOOD.. => "Good",
            SIGNAL_OK.. => "Fair",
            _ => "Weak",
        }
    }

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

/// Input: `IN-USE:BSSID:SSID:CHAN:FREQ:RATE:SIGNAL:SECURITY` lines. Keeps the strongest
/// entry per SSID, connected first, then by signal.
pub fn parse_networks(output: &str, saved: &[Profile]) -> Vec<Network> {
    let mut networks: Vec<Network> = Vec::new();
    for fields in output.lines().map(split_terse) {
        let [in_use, bssid, ssid, channel, frequency, rate, signal, security] = fields.as_slice() else { continue };
        if ssid.is_empty() {
            continue;
        }
        let security = security.trim();
        let profile = saved.iter().find(|profile| profile.name == *ssid);
        let candidate = Network {
            ssid: ssid.clone(),
            signal: signal.parse().unwrap_or(0),
            secured: !security.is_empty() && security != OPEN_SECURITY_MARKER,
            connected: in_use == "*",
            saved: profile.is_some(),
            security: security.to_owned(),
            bssid: bssid.clone(),
            channel: channel.clone(),
            frequency_mhz: frequency.split_whitespace().next().and_then(|mhz| mhz.parse().ok()).unwrap_or(0),
            rate: rate.clone(),
            autoconnect: profile.is_some_and(|profile| profile.autoconnect),
            link: None,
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

/// Input: `NAME:TYPE:AUTOCONNECT` lines; returns the Wi-Fi profiles.
pub fn parse_saved(output: &str) -> Vec<Profile> {
    output
        .lines()
        .map(split_terse)
        .filter_map(|fields| match fields.as_slice() {
            [name, kind, autoconnect] if kind == WIFI_CONNECTION_TYPE => {
                Some(Profile { name: name.clone(), autoconnect: autoconnect == "yes" })
            }
            _ => None,
        })
        .collect()
}

/// Input: `IP4.ADDRESS[1]:..`, `IP4.GATEWAY:..`, `IP4.DNS[n]:..` lines of an active connection.
pub fn parse_link(output: &str) -> Option<LinkInfo> {
    let mut link = LinkInfo::default();
    for fields in output.lines().map(split_terse) {
        let [key, value] = fields.as_slice() else { continue };
        let key = key.split('[').next().unwrap_or(key);
        match key {
            "IP4.ADDRESS" if link.address.is_empty() => link.address = value.clone(),
            "IP4.GATEWAY" => link.gateway = value.clone(),
            "IP4.DNS" => link.dns.push(value.clone()),
            _ => {}
        }
    }
    (!link.address.is_empty()).then_some(link)
}

pub fn read_state() -> WifiState {
    let enabled = cmd::read(NMCLI, &["radio", "wifi"]).trim() == "enabled";
    if !enabled {
        return WifiState { enabled, networks: Vec::new() };
    }
    let saved = parse_saved(&cmd::read(NMCLI, &["-t", "-f", "NAME,TYPE,AUTOCONNECT", "connection", "show"]));
    let fields = "IN-USE,BSSID,SSID,CHAN,FREQ,RATE,SIGNAL,SECURITY";
    let listing = cmd::read(NMCLI, &["-t", "-f", fields, "device", "wifi", "list", "--rescan", "no"]);
    let mut networks = parse_networks(&listing, &saved);
    if let Some(active) = networks.iter_mut().find(|network| network.connected) {
        let output = cmd::read(NMCLI, &["-t", "-f", "IP4.ADDRESS,IP4.GATEWAY,IP4.DNS", "connection", "show", "id", &active.ssid]);
        active.link = parse_link(&output);
    }
    WifiState { enabled, networks }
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

/// Stored pre-shared key of a saved profile, read on demand only (never during polling).
pub fn read_password(ssid: &str) -> Result<String, String> {
    let output = cmd::run(NMCLI, &["-s", "-g", "802-11-wireless-security.psk", "connection", "show", "id", ssid], None, QUICK_TIMEOUT);
    let password = output.text.trim();
    if output.success && !password.is_empty() {
        return Ok(password.to_owned());
    }
    Err(format!("No stored password for {ssid}"))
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

    fn profile(name: &str) -> Profile {
        Profile { name: name.to_owned(), autoconnect: true }
    }

    #[test]
    fn dedupes_by_ssid_and_keeps_connected_first() {
        let listing = concat!(
            " :aa\\:01:Cafe:6:2437 MHz:130 Mbit/s:30:WPA2\n",
            "*:aa\\:02:Home:36:5180 MHz:540 Mbit/s:60:WPA2\n",
            " :aa\\:03:Home:40:5200 MHz:540 Mbit/s:90:WPA2\n",
            " :aa\\:04::1:2412 MHz:54 Mbit/s:50:WPA2\n",
            " :aa\\:05:Open:1:2412 MHz:54 Mbit/s:70:\n",
        );
        let networks = parse_networks(listing, &[profile("Cafe")]);
        let names: Vec<_> = networks.iter().map(|n| n.ssid.as_str()).collect();
        assert_eq!(names, ["Home", "Open", "Cafe"]);
        assert!(networks[0].connected && networks[0].signal == 60);
        assert_eq!(networks[0].bssid, "aa:02");
        assert_eq!(networks[0].band(), Some("5 GHz"));
        assert!(!networks[1].secured);
        assert_eq!(networks[1].security_label(), "None (open)");
        assert!(networks[2].saved && networks[2].autoconnect);
        assert_eq!(networks[2].band(), Some("2.4 GHz"));
    }

    #[test]
    fn picks_wifi_profiles_only() {
        let saved = parse_saved("Home:802-11-wireless:yes\nvpn:tun:yes\nCafe:802-11-wireless:no\n");
        assert_eq!(saved, [profile("Home"), Profile { name: "Cafe".to_owned(), autoconnect: false }]);
    }

    #[test]
    fn parses_link_info() {
        let output = "IP4.ADDRESS[1]:192.168.0.7/24\nIP4.GATEWAY:192.168.0.1\nIP4.DNS[1]:1.1.1.1\nIP4.DNS[2]:9.9.9.9\n";
        let link = parse_link(output).expect("link");
        assert_eq!((link.address.as_str(), link.gateway.as_str()), ("192.168.0.7/24", "192.168.0.1"));
        assert_eq!(link.dns, ["1.1.1.1", "9.9.9.9"]);
        assert_eq!(parse_link(""), None);
    }
}
