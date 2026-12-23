//! Wi-Fi backend over nmcli: pure parsers plus thin command wrappers.
//! Passwords go through stdin (`nmcli --ask`), never argv.

use crate::cmd::{self, CONNECT_TIMEOUT, QUICK_TIMEOUT};
use crate::portal::{self, Access};
use std::io::ErrorKind;
use std::process::{Command, Stdio};
use std::time::Duration;

const NMCLI: &str = "nmcli";
const WIFI_CONNECTION_TYPE: &str = "802-11-wireless";
const SIGNAL_EXCELLENT: u32 = 75;
const SIGNAL_GOOD: u32 = 50;
const SIGNAL_OK: u32 = 25;

const BAND_5_GHZ_FROM_MHZ: u32 = 4900;
const BAND_6_GHZ_FROM_MHZ: u32 = 5925;
/// Last resort when the portal does not name its page; fails in browsers with HTTPS-only mode.
const PORTAL_FALLBACK_URL: &str = "http://nmcheck.gnome.org/";
const OPEN_SECURITY_MARKER: &str = "--";
/// nmcli gives up on its own before `CONNECT_TIMEOUT` kills it, so it can still clean up.
const NMCLI_WAIT: Duration = Duration::from_secs(30);
const _: () = assert!(NMCLI_WAIT.as_secs() < CONNECT_TIMEOUT.as_secs(), "nmcli must time out before it is killed");
/// Connect errors are matched as text, so nmcli must not translate them.
const UNTRANSLATED: (&str, &str) = ("LC_ALL", "C");
/// Lower-case nmcli/NetworkManager texts of a rejected or missing key.
const AUTH_FAILURE_MARKERS: [&str; 3] = ["secrets were required", "no-secrets", "802-11-wireless-security.psk"];
/// Security flags whose personal mode uses a WPA pre-shared key.
const WPA_PSK_FLAGS: [&str; 2] = ["WPA1", "WPA2"];
const WPA_MIN_LEN: usize = 8;
const WPA_MAX_LEN: usize = 63;
const WPA_HEX_KEY_LEN: usize = 64;
/// Enhanced Open (and its transition mode): encrypted, but without any credentials.
const PASSWORDLESS_FLAGS: [&str; 3] = [OPEN_SECURITY_MARKER, "OWE", "OWE-TM"];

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
    /// Joining needs a password or credentials.
    pub secured: bool,
    pub connected: bool,
    pub saved: bool,
    pub profile_uuid: Option<String>,
    /// Raw nmcli security flags, e.g. `WPA1 WPA2`; empty for open networks.
    pub security: String,
    pub bssid: String,
    pub channel: String,
    pub frequency_mhz: u32,
    pub rate: String,
    pub autoconnect: bool,
    pub link: Option<LinkInfo>,
    /// Associated, but the internet is blocked until a welcome page is confirmed.
    pub needs_sign_in: bool,
}

/// A saved Wi-Fi profile.
#[derive(Clone, Debug, PartialEq)]
pub struct Profile {
    pub name: String,
    pub uuid: String,
    pub ssid: Option<String>,
    pub autoconnect: bool,
    pub active: bool,
}

impl Profile {
    fn network_name(&self) -> &str {
        self.ssid.as_deref().unwrap_or(&self.name)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct WifiState {
    pub enabled: bool,
    pub networks: Vec<Network>,
}

impl Network {
    pub fn profile_selector(&self) -> (&'static str, &str) {
        self.profile_uuid.as_deref().map_or(("id", self.ssid.as_str()), |uuid| ("uuid", uuid))
    }

    pub fn security_label(&self) -> &str {
        if self.secured {
            return &self.security;
        }
        match self.security.as_str() {
            "OWE-TM" => "Enhanced Open or open (no password)",
            "OWE" => "Enhanced Open (no password)",
            _ => "None (open)",
        }
    }

    /// Strongest protocol only, e.g. `WPA2 Enterprise`; the full flags go in the details.
    pub fn security_short(&self) -> String {
        if !self.secured {
            return match self.security.as_str() {
                "OWE" => "Enhanced Open",
                "OWE-TM" => "Enhanced Open / Open",
                _ => "Open",
            }.to_owned();
        }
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

    pub fn lock_icon(&self) -> &'static str {
        if self.secured || self.security == "OWE" { "changes-prevent-symbolic" } else { "changes-allow-symbolic" }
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

fn needs_password(security: &str) -> bool {
    !security.split_whitespace().all(|flag| PASSWORDLESS_FLAGS.contains(&flag))
}

/// Input: `IN-USE:BSSID:SSID:CHAN:FREQ:RATE:SIGNAL:SECURITY` lines. Keeps the strongest
/// entry per SSID, connected first, then by signal. Use the profile's SSID for the
/// active AP because Enhanced Open transition mode can associate with a hidden twin.
pub fn parse_networks(output: &str, saved: &[Profile]) -> Vec<Network> {
    let mut networks: Vec<Network> = Vec::new();
    let active = saved.iter().find(|profile| profile.active);
    for fields in output.lines().map(split_terse) {
        let [in_use, bssid, ssid, channel, frequency, rate, signal, security] = fields.as_slice() else { continue };
        let connected = in_use == "*";
        let profile = connected
            .then(|| saved.iter().find(|profile| profile.active && profile.network_name() == ssid).or(active))
            .flatten()
            .or_else(|| saved.iter().find(|profile| profile.network_name() == ssid));
        let ssid = profile.filter(|_| connected).map_or(ssid.as_str(), Profile::network_name);
        if ssid.is_empty() {
            continue;
        }
        let security = security.trim();
        let candidate = Network {
            ssid: ssid.to_owned(),
            signal: signal.parse().unwrap_or(0),
            secured: needs_password(security),
            connected,
            saved: profile.is_some(),
            profile_uuid: profile.map(|profile| profile.uuid.clone()),
            security: security.to_owned(),
            bssid: bssid.clone(),
            channel: channel.clone(),
            frequency_mhz: frequency.split_whitespace().next().and_then(|mhz| mhz.parse().ok()).unwrap_or(0),
            rate: rate.clone(),
            autoconnect: profile.is_some_and(|profile| profile.autoconnect),
            link: None,
            needs_sign_in: false,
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

/// Input: `NAME:UUID:TYPE:AUTOCONNECT:ACTIVE` lines; returns the Wi-Fi profiles.
pub fn parse_saved(output: &str) -> Vec<Profile> {
    output
        .lines()
        .map(split_terse)
        .filter_map(|fields| match fields.as_slice() {
            [name, uuid, kind, autoconnect, active] if kind == WIFI_CONNECTION_TYPE && !uuid.is_empty() => {
                Some(Profile { name: name.clone(), uuid: uuid.clone(), ssid: None, autoconnect: autoconnect == "yes", active: active == "yes" })
            }
            _ => None,
        })
        .collect()
}

fn read_profiles() -> Vec<Profile> {
    let mut profiles = parse_saved(&cmd::read(NMCLI, &["-t", "-f", "NAME,UUID,TYPE,AUTOCONNECT,ACTIVE", "connection", "show"]));
    if profiles.is_empty() {
        return profiles;
    }
    let mut args = vec!["-t", "-f", "connection.uuid,802-11-wireless.ssid", "connection", "show"];
    for profile in profiles.iter() {
        args.extend(["uuid", &profile.uuid]);
    }
    let output = cmd::read(NMCLI, &args);
    apply_profile_ssids(&mut profiles, &output);
    profiles
}

fn apply_profile_ssids(profiles: &mut [Profile], output: &str) {
    for block in output.split("\n\n") {
        let mut fields = block.lines().filter_map(|line| line.split_once(':'));
        let Some(("connection.uuid", uuid)) = fields.next() else { continue };
        let Some(("802-11-wireless.ssid", ssid)) = fields.next() else { continue };
        if let Some(profile) = profiles.iter_mut().find(|profile| profile.uuid == uuid) {
            profile.ssid = Some(profile_ssid(ssid));
        }
    }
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
    let saved = read_profiles();
    let fields = "IN-USE,BSSID,SSID,CHAN,FREQ,RATE,SIGNAL,SECURITY";
    let listing = cmd::read(NMCLI, &["-t", "-f", fields, "device", "wifi", "list", "--rescan", "no"]);
    let mut networks = parse_networks(&listing, &saved);
    if let Some(active) = networks.iter_mut().find(|network| network.connected) {
        let (key, profile) = active.profile_selector();
        let output = cmd::read(NMCLI, &["-t", "-f", "IP4.ADDRESS,IP4.GATEWAY,IP4.DNS", "connection", "show", key, profile]);
        if active.security == "OWE-TM" {
            let security = cmd::run(NMCLI, &["-g", "802-11-wireless-security.key-mgmt", "connection", "show", key, profile], None, QUICK_TIMEOUT);
            if security.success {
                match security.text.trim() {
                    "owe" => active.security = "OWE".to_owned(),
                    "" | "--" => active.security = OPEN_SECURITY_MARKER.to_owned(),
                    _ => {}
                }
            }
        }
        active.link = parse_link(&output);
        active.needs_sign_in = is_blocked(&cmd::read(NMCLI, &["networking", "connectivity"]));
    }
    WifiState { enabled, networks }
}

/// Open the full NetworkManager profile editor on demand, with nmtui as a fallback.
pub fn edit_profile(uuid: &str) -> Result<(), String> {
    let flag = format!("--edit={uuid}");
    match run_editor("nm-connection-editor", &[&flag]) {
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        result => return result.map_err(|error| error.to_string()),
    }

    for (terminal, args) in [
        ("xdg-terminal-exec", &["nmtui-edit", uuid][..]),
        ("foot", &["-e", "nmtui-edit", uuid][..]),
        ("alacritty", &["-e", "nmtui-edit", uuid][..]),
    ] {
        match run_editor(terminal, args) {
            Err(error) if error.kind() == ErrorKind::NotFound => continue,
            result => return result.map_err(|error| error.to_string()),
        }
    }
    Err("Wi-Fi profile editing requires nm-connection-editor or a terminal for nmtui-edit".to_owned())
}

fn run_editor(program: &str, args: &[&str]) -> std::io::Result<()> {
    let status = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()?;
    if status.success() {
        return Ok(());
    }
    Err(std::io::Error::other(format!("{program} exited with {status}")))
}

/// NetworkManager connectivity states of a link without working internet.
fn is_blocked(connectivity: &str) -> bool {
    matches!(connectivity.trim(), "portal" | "limited")
}

/// Opens the portal's welcome page on request.
pub fn open_sign_in_page() -> Result<(), String> {
    match portal::detect() {
        Access::Online => Err("Already online, no sign-in needed".to_owned()),
        Access::Portal(url) => open_in_browser(&url),
        Access::Unknown => open_in_browser(PORTAL_FALLBACK_URL),
    }
}

/// Probes the fresh connection and opens the welcome page if it is blocked.
pub fn sign_in_if_blocked() -> Result<(), String> {
    match portal::detect() {
        Access::Online => Ok(()),
        Access::Portal(url) => open_in_browser(&url),
        Access::Unknown if is_blocked(&cmd::read(NMCLI, &["networking", "connectivity"])) => open_in_browser(PORTAL_FALLBACK_URL),
        Access::Unknown => Ok(()),
    }
}

/// Does not wait for the browser.
fn open_in_browser(url: &str) -> Result<(), String> {
    Command::new("xdg-open")
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(drop)
        .map_err(|error| format!("Cannot open a browser: {error}"))
}

pub fn rescan() -> Result<(), String> {
    outcome(cmd::run(NMCLI, &["device", "wifi", "rescan"], None, QUICK_TIMEOUT))
}

pub fn set_enabled(enabled: bool) -> Result<(), String> {
    outcome(cmd::run(NMCLI, &["radio", "wifi", if enabled { "on" } else { "off" }], None, QUICK_TIMEOUT))
}

fn first_line(text: &str) -> String {
    text.lines().find(|line| !line.trim().is_empty()).unwrap_or("Failed").trim().to_owned()
}

fn outcome(output: cmd::Output) -> Result<(), String> {
    if output.success {
        return Ok(());
    }
    let details = output.text.trim();
    Err(if details.is_empty() { "Failed" } else { details }.to_owned())
}

/// Why joining a network failed. `WrongPassword` lets the UI ask for the password again.
#[derive(Clone, Debug, PartialEq)]
pub enum ConnectError {
    WrongPassword,
    Failed(String),
}

pub struct ConnectFailure {
    pub reason: ConnectError,
    pub details: String,
}

#[derive(Default)]
pub struct Connection {
    pub open_fallback: bool,
    pub details: String,
}

impl ConnectError {
    pub fn message(&self, ssid: &str) -> String {
        match self {
            Self::WrongPassword => format!("Wrong password for {ssid}"),
            Self::Failed(reason) => format!("Cannot connect to {ssid}: {reason}"),
        }
    }
}

/// Saved networks reuse their profile; others are created, with `password` if given.
pub fn connect(network: &Network, password: Option<&str>) -> Result<Connection, ConnectFailure> {
    let result = match password {
        Some(password) => join_with_password(&network.ssid, password),
        None if network.saved => {
            let (key, profile) = network.profile_selector();
            activate_saved(key, profile)
        }
        None if network.security == "OWE-TM" => return join_transition_network(network),
        None if !network.secured => {
            return join_new_profile(network, network.security == "OWE")
                .map(|details| Connection { details, ..Connection::default() });
        }
        None => join(&network.ssid, None),
    };
    result.map(|()| Connection::default())
}

/// A saved profile whose stored key is rejected fails fast ("secrets were required"): no
/// agent is registered, so nothing can prompt or answer with stale input.
fn activate_saved(key: &str, profile: &str) -> Result<(), ConnectFailure> {
    let wait = NMCLI_WAIT.as_secs().to_string();
    let result = connect_outcome(nmcli_untranslated(&["--wait", &wait, "connection", "up", key, profile], None), None);
    if result.is_err() {
        // `--wait` expiring leaves NetworkManager retrying in the background.
        nmcli_untranslated(&["connection", "down", key, profile], None);
    }
    result
}

/// OWE transition mode also advertises an unencrypted leg. If Enhanced Open fails,
/// try that leg with an explicitly open profile. Saved profiles keep their security settings.
fn join_transition_network(network: &Network) -> Result<Connection, ConnectFailure> {
    match join_new_profile(network, true) {
        Ok(details) => Ok(Connection { details, ..Connection::default() }),
        Err(encrypted) => {
            let details = format!("Enhanced Open failed:\n{}", encrypted.details);
            match join_new_profile(network, false) {
                Ok(warning) => Ok(Connection { open_fallback: true, details: append_details(details, &warning) }),
                Err(mut open) => {
                    open.details = append_details(details, &format!("Open Wi-Fi failed:\n{}", open.details));
                    Err(open)
                }
            }
        }
    }
}

fn join_new_profile(network: &Network, owe: bool) -> Result<String, ConnectFailure> {
    // Choose the UUID before adding the profile so cleanup only touches this attempt.
    let uuid = std::fs::read_to_string("/proc/sys/kernel/random/uuid").map_err(|error| {
        let details = format!("Cannot generate a Wi-Fi profile UUID: {error}");
        ConnectFailure { reason: ConnectError::Failed(details.clone()), details }
    })?;
    let uuid = uuid.trim();
    let mut add = vec![
        "connection", "add", "type", "wifi", "ifname", "*", "con-name", &network.ssid,
        "ssid", &network.ssid, "connection.uuid", uuid, "autoconnect", "no",
    ];
    if owe {
        add.extend(["wifi-sec.key-mgmt", "owe"]);
    }
    if let Err(mut failure) = connect_outcome(nmcli_quick(&add), None) {
        // A timeout can race with the profile being added by NetworkManager.
        clean_up_profile(uuid, &mut failure);
        return Err(failure);
    }

    let wait = NMCLI_WAIT.as_secs().to_string();
    let mut up = vec!["--wait", &wait, "connection", "up", "uuid", uuid];
    if !network.bssid.is_empty() {
        up.extend(["ap", &network.bssid]);
    }
    if let Err(mut failure) = connect_outcome(nmcli_untranslated(&up, None), None) {
        clean_up_profile(uuid, &mut failure);
        return Err(failure);
    }
    let output = nmcli_quick(&["connection", "modify", "uuid", uuid, "autoconnect", "yes"]);
    Ok(if output.success { String::new() } else { format!("Could not enable auto-join:\n{}", output.text) })
}

fn clean_up_profile(uuid: &str, failure: &mut ConnectFailure) {
    let deleted = nmcli_quick(&["connection", "delete", "uuid", uuid]);
    if !deleted.success && !deleted.text.contains("unknown connection") {
        failure.details.push_str("\nCould not clean up the temporary profile:\n");
        failure.details.push_str(deleted.text.trim());
    }
}

fn append_details(mut details: String, more: &str) -> String {
    if !more.is_empty() {
        details.push_str("\n\n");
        details.push_str(more);
    }
    details
}

/// Joins with a freshly typed password, starting from a clean slate: nmcli's secret agent
/// pre-fills its prompt with a profile's stored key, so the typed password would be appended
/// to an old wrong one. A failed attempt leaves no profile behind (NetworkManager would keep
/// retrying the wrong key, and the row would turn into a dead-end "Saved").
fn join_with_password(ssid: &str, password: &str) -> Result<(), ConnectFailure> {
    delete_profiles(ssid);
    let result = join(ssid, Some(password));
    if result.is_err() {
        delete_profiles(ssid);
    }
    result
}

/// `nmcli device wifi connect` detects the security type; the password goes via stdin.
fn join(ssid: &str, password: Option<&str>) -> Result<(), ConnectFailure> {
    let wait = NMCLI_WAIT.as_secs().to_string();
    let mut args = vec!["--wait", &wait, "device", "wifi", "connect", ssid];
    if password.is_some() {
        // Only with --ask does nmcli read the key from stdin (it never touches argv).
        args.insert(0, "--ask");
    }
    connect_outcome(nmcli_untranslated(&args, password), password)
}

/// Every Wi-Fi profile for `ssid`, whatever its name ("Cafe", "Cafe 1", ...).
fn delete_profiles(ssid: &str) {
    for profile in read_profiles().into_iter().filter(|profile| profile.ssid.as_deref() == Some(ssid)) {
        nmcli_untranslated(&["connection", "delete", "uuid", &profile.uuid], None);
    }
}

/// `-g` output escapes colons like terse mode; only the line break is nmcli's own.
fn profile_ssid(output: &str) -> String {
    let line = output.strip_suffix('\n').unwrap_or(output);
    split_terse(line).concat()
}

fn nmcli_untranslated(args: &[&str], stdin_text: Option<&str>) -> cmd::Output {
    cmd::run_with_env(NMCLI, args, &[UNTRANSLATED], stdin_text, CONNECT_TIMEOUT)
}

fn nmcli_quick(args: &[&str]) -> cmd::Output {
    cmd::run_with_env(NMCLI, args, &[UNTRANSLATED], None, QUICK_TIMEOUT)
}

fn connect_outcome(output: cmd::Output, password: Option<&str>) -> Result<(), ConnectFailure> {
    if output.success {
        return Ok(());
    }
    if output.text.trim().is_empty() {
        return Err(ConnectFailure { reason: ConnectError::Failed("No response from NetworkManager".to_owned()), details: String::new() });
    }
    let details = match password.filter(|password| !password.is_empty()) {
        Some(password) => output.text.replace(password, "[redacted]"),
        None => output.text,
    };
    Err(ConnectFailure { reason: classify_failure(&details), details })
}

/// Input: nmcli's untranslated stdout + stderr, which may start with its "Password:" prompt.
fn classify_failure(text: &str) -> ConnectError {
    let lower = text.to_lowercase();
    if AUTH_FAILURE_MARKERS.iter().any(|marker| lower.contains(marker)) {
        return ConnectError::WrongPassword;
    }
    let line = text.lines().find_map(|line| line.find("Error:").map(|at| &line[at..])).map_or_else(|| first_line(text), str::to_owned);
    let reason = line.trim_start_matches("Error:").trim().trim_start_matches("Connection activation failed:").trim();
    ConnectError::Failed(if reason.is_empty() { "unknown error".to_owned() } else { reason.trim_end_matches('.').to_owned() })
}

/// WPA(2) personal keys are 8–63 printable ASCII characters or 64 hex digits; NetworkManager
/// rejects anything else before even trying. WPA3-only (SAE) and WEP only need some input.
pub fn password_problem(security: &str, password: &str) -> Option<&'static str> {
    if password.is_empty() {
        return Some("Enter the password");
    }
    let uses_wpa_psk = security.split_whitespace().any(|flag| WPA_PSK_FLAGS.contains(&flag));
    if !uses_wpa_psk {
        return None;
    }
    let is_hex_key = password.len() == WPA_HEX_KEY_LEN && password.chars().all(|c| c.is_ascii_hexdigit());
    let is_passphrase = (WPA_MIN_LEN..=WPA_MAX_LEN).contains(&password.len()) && password.chars().all(|c| c.is_ascii_graphic() || c == ' ');
    if is_hex_key || is_passphrase {
        return None;
    }
    if !password.is_ascii() {
        return Some("WPA passwords use plain ASCII characters only");
    }
    Some("WPA passwords have 8 to 63 characters")
}

/// Stored pre-shared key of a saved profile, read on demand only (never during polling).
pub fn read_password(network: &Network) -> Result<String, String> {
    let (key, profile) = network.profile_selector();
    let output = cmd::run(NMCLI, &["-s", "-g", "802-11-wireless-security.psk", "connection", "show", key, profile], None, QUICK_TIMEOUT);
    let password = output.text.trim();
    if output.success && !password.is_empty() {
        return Ok(password.to_owned());
    }
    Err(format!("No stored password for {}", network.ssid))
}

pub fn disconnect(network: &Network) -> Result<(), String> {
    let (key, profile) = network.profile_selector();
    outcome(cmd::run(NMCLI, &["connection", "down", key, profile], None, QUICK_TIMEOUT))
}

pub fn forget(network: &Network) -> Result<(), String> {
    let (key, profile) = network.profile_selector();
    outcome(cmd::run(NMCLI, &["connection", "delete", key, profile], None, QUICK_TIMEOUT))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_escaped_colons() {
        assert_eq!(split_terse(r"*:My\:Net:80:WPA2"), ["*", "My:Net", "80", "WPA2"]);
    }

    fn profile(name: &str) -> Profile {
        Profile { name: name.to_owned(), uuid: format!("{name}-uuid"), ssid: None, autoconnect: true, active: false }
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
    fn classifies_rejected_keys_as_wrong_password() {
        let text = "Password: Error: Connection activation failed: Secrets were required, but not provided.\n";
        assert_eq!(classify_failure(text), ConnectError::WrongPassword);
        assert_eq!(classify_failure("Error: 802-11-wireless-security.psk: property is invalid.\n"), ConnectError::WrongPassword);
    }

    #[test]
    fn other_failures_keep_a_readable_reason() {
        let text = "Error: Connection activation failed: The Wi-Fi network could not be found.\n";
        assert_eq!(classify_failure(text), ConnectError::Failed("The Wi-Fi network could not be found".to_owned()));
        assert_eq!(classify_failure("Error: Timeout expired (30 seconds)\n"), ConnectError::Failed("Timeout expired (30 seconds)".to_owned()));
    }

    #[test]
    fn connection_failure_preserves_diagnostics_and_redacts_typed_password() {
        let output = cmd::Output {
            success: false,
            text: "Error: Connection activation failed: Secrets were required\nInput: example-password".to_owned(),
        };
        let failure = connect_outcome(output, Some("example-password")).unwrap_err();
        assert_eq!(failure.reason, ConnectError::WrongPassword);
        assert_eq!(failure.details, "Error: Connection activation failed: Secrets were required\nInput: [redacted]");
    }

    #[test]
    fn profile_ssid_resolves_escapes_and_keeps_spaces() {
        assert_eq!(profile_ssid("My\\:Net \n"), "My:Net ");
        assert_eq!(profile_ssid("Kotrübenkanal+\n"), "Kotrübenkanal+");
    }

    #[test]
    fn validates_wpa_passwords_before_connecting() {
        assert_eq!(password_problem("WPA2", ""), Some("Enter the password"));
        assert!(password_problem("WPA2", "short").is_some());
        assert!(password_problem("WPA1 WPA2", "pässwort123").is_some());
        assert_eq!(password_problem("WPA2 WPA3", "correct horse"), None);
        assert_eq!(password_problem("WPA2", &"a".repeat(64)), None);
        assert!(password_problem("WPA2", &"g".repeat(64)).is_some());
        assert_eq!(password_problem("WPA3", "short"), None);
        assert_eq!(password_problem("WEP", "abcde"), None);
    }

    #[test]
    fn enhanced_open_needs_no_password() {
        for security in ["", "--", "OWE", "OWE-TM"] {
            assert!(!needs_password(security), "{security}");
        }
        for security in ["WEP", "WPA2", "WPA2 WPA3", "WPA2 802.1X"] {
            assert!(needs_password(security), "{security}");
        }
    }

    #[test]
    fn names_hidden_twin_after_its_active_profile() {
        let listing = concat!(
            "*:aa\\:01:Cafe-owe-tr:1:2412 MHz:54 Mbit/s:60:OWE\n",
            " :aa\\:02:Cafe:1:2412 MHz:54 Mbit/s:90:OWE-TM\n",
        );
        let networks = parse_networks(listing, &[Profile { active: true, ..profile("Cafe") }]);
        assert_eq!(networks.len(), 1);
        assert!(networks[0].ssid == "Cafe" && networks[0].connected && networks[0].saved);
    }

    #[test]
    fn picks_wifi_profiles_only() {
        let saved = parse_saved("Home:Home-uuid:802-11-wireless:yes:no\nvpn:vpn-uuid:tun:yes:yes\nCafe:Cafe-uuid:802-11-wireless:no:no\n");
        assert_eq!(saved, [profile("Home"), Profile { autoconnect: false, ..profile("Cafe") }]);
    }

    #[test]
    fn matches_a_renamed_profile_to_its_broadcast_ssid() {
        let mut saved = [profile("Guest profile"), profile("Office profile")];
        apply_profile_ssids(&mut saved, concat!(
            "connection.uuid:Guest profile-uuid\n802-11-wireless.ssid:Guest\\:Wi-Fi\n\n",
            "connection.uuid:Office profile-uuid\n802-11-wireless.ssid:Office Wi-Fi\n",
        ));
        let listing = r" :aa\:01:Guest\:Wi-Fi:6:2437 MHz:130 Mbit/s:30:WPA2";
        let networks = parse_networks(listing, &saved);
        assert_eq!(networks[0].profile_selector(), ("uuid", "Guest profile-uuid"));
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
