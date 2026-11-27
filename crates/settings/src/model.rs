//! Settings state, the row model derived from it, and text-field editing. Pure: no Wayland, no I/O.

use crate::bluetooth::{BluetoothState, Device};
use crate::wifi::{Network, WifiState};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Wifi,
    Bluetooth,
}

pub const PAGES: [Page; 2] = [Page::Wifi, Page::Bluetooth];

impl Page {
    pub fn title(self) -> &'static str {
        match self {
            Page::Wifi => "Wi-Fi",
            Page::Bluetooth => "Bluetooth",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Page::Wifi => "network-wireless-symbolic",
            Page::Bluetooth => "bluetooth-active-symbolic",
        }
    }

    pub fn index(self) -> usize {
        PAGES.iter().position(|page| *page == self).unwrap_or(0)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    WifiConnect(String),
    WifiPrompt(String),
    WifiDisconnect(String),
    WifiForget(String),
    BluetoothConnect(String),
    BluetoothDisconnect(String),
    BluetoothPair(String),
    BluetoothRemove(String),
}

#[derive(Clone, Debug, PartialEq)]
pub struct RowButton {
    pub label: &'static str,
    pub command: Command,
}

#[derive(Clone, Debug, PartialEq)]
pub enum RowKind {
    Section,
    Item,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub kind: RowKind,
    /// Stable identity (SSID or address); ties a password prompt to its row.
    pub key: String,
    pub icon: &'static str,
    pub title: String,
    pub detail: String,
    /// Label/value pairs shown when the row is expanded via its info button.
    pub details: Vec<(String, String)>,
    /// Adds a "Password" line to the details; the value is fetched on demand.
    pub reveals_password: bool,
    pub highlighted: bool,
    pub primary: Option<Command>,
    pub buttons: Vec<RowButton>,
}

impl Row {
    fn section(title: &str) -> Self {
        Self {
            kind: RowKind::Section,
            key: title.to_owned(),
            icon: "",
            title: title.to_owned(),
            detail: String::new(),
            details: Vec::new(),
            reveals_password: false,
            highlighted: false,
            primary: None,
            buttons: Vec::new(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Page(Page),
    Toggle,
    Scan,
    Row(usize),
    Button(usize, usize),
    Info(usize),
    Reveal(usize),
    Copy(usize),
    PromptField,
    PromptConnect,
    PromptCancel,
}

#[derive(Clone, Debug, Default)]
pub struct Prompt {
    pub ssid: String,
    pub password: String,
}

#[derive(Clone, Debug)]
pub struct Status {
    pub text: String,
    pub is_error: bool,
}

pub struct Model {
    pub page: Page,
    pub wifi: Option<WifiState>,
    pub bluetooth: Option<BluetoothState>,
    pub scroll: [f32; PAGES.len()],
    pub scanning: [bool; PAGES.len()],
    pub prompt: Option<Prompt>,
    /// Key of the row whose details are open (one at a time).
    pub expanded: Option<String>,
    /// SSID and password currently shown in clear text.
    pub revealed: Option<(String, String)>,
    pub status: Option<Status>,
    pub hover: Option<Hit>,
    pub pressed: Option<Hit>,
}

impl Model {
    pub fn new(page: Page) -> Self {
        Self {
            page,
            wifi: None,
            bluetooth: None,
            scroll: [0.0; PAGES.len()],
            scanning: [false; PAGES.len()],
            prompt: None,
            expanded: None,
            revealed: None,
            status: None,
            hover: None,
            pressed: None,
        }
    }

    pub fn switch_page(&mut self, page: Page) {
        self.page = page;
        self.prompt = None;
        self.expanded = None;
        self.revealed = None;
        self.status = None;
    }

    pub fn toggle_expanded(&mut self, key: &str) {
        self.revealed = None;
        self.expanded = if self.expanded.as_deref() == Some(key) { None } else { Some(key.to_owned()) };
    }

    pub fn radio_enabled(&self) -> bool {
        match self.page {
            Page::Wifi => self.wifi.as_ref().is_some_and(|wifi| wifi.enabled),
            Page::Bluetooth => self.bluetooth.as_ref().is_some_and(|bluetooth| bluetooth.powered),
        }
    }

    pub fn page_loaded(&self) -> bool {
        match self.page {
            Page::Wifi => self.wifi.is_some(),
            Page::Bluetooth => self.bluetooth.is_some(),
        }
    }

    pub fn rows(&self) -> Vec<Row> {
        match self.page {
            Page::Wifi => self.wifi.as_ref().map(wifi_rows).unwrap_or_default(),
            Page::Bluetooth => self.bluetooth.as_ref().map(bluetooth_rows).unwrap_or_default(),
        }
    }

    pub fn empty_message(&self) -> Option<&'static str> {
        if !self.page_loaded() {
            return Some("Loading…");
        }
        match (self.page, self.radio_enabled()) {
            (Page::Wifi, false) => Some("Wi-Fi is turned off"),
            (Page::Bluetooth, false) => Some("Bluetooth is turned off"),
            (Page::Wifi, true) => Some("No networks found"),
            (Page::Bluetooth, true) => Some("No devices found. Press the refresh button to scan."),
        }
        .filter(|_| self.rows().is_empty())
    }

    pub fn set_status(&mut self, text: impl Into<String>, is_error: bool) {
        self.status = Some(Status { text: text.into(), is_error });
    }
}

fn wifi_rows(wifi: &WifiState) -> Vec<Row> {
    wifi.networks.iter().map(wifi_row).collect()
}

fn pair(label: &str, value: impl Into<String>) -> (String, String) {
    (label.to_owned(), value.into())
}

fn wifi_details(network: &Network) -> Vec<(String, String)> {
    let mut details = vec![pair("Security", network.security_label())];
    details.push(pair("Signal", format!("{}% · {}", network.signal, network.signal_quality())));
    if let Some(band) = network.band() {
        details.push(pair("Band", format!("{band} · channel {}", network.channel)));
    }
    if !network.rate.is_empty() {
        details.push(pair(if network.connected { "Link speed" } else { "Max rate" }, network.rate.as_str()));
    }
    let profile = match (network.saved, network.autoconnect) {
        (false, _) => "Not saved",
        (true, true) => "Saved · joins automatically",
        (true, false) => "Saved · manual join",
    };
    details.push(pair("Profile", profile));
    if let Some(link) = &network.link {
        details.push(pair("IP address", link.address.as_str()));
        if !link.gateway.is_empty() {
            details.push(pair("Router", link.gateway.as_str()));
        }
        if !link.dns.is_empty() {
            details.push(pair("DNS", link.dns.join(", ")));
        }
    }
    if !network.bssid.is_empty() {
        details.push(pair("BSSID", network.bssid.as_str()));
    }
    details
}

fn wifi_row(network: &Network) -> Row {
    let state = match (network.connected, network.saved) {
        (true, _) => "Connected",
        (_, true) => "Saved",
        _ => "Available",
    };
    let security = if network.secured { network.security_short() } else { "Open".to_owned() };
    // The connected row shares its width with two buttons; its band is in the details.
    let band = network.band().filter(|_| !network.connected);
    let detail = [Some(state), Some(security.as_str()), band].into_iter().flatten().collect::<Vec<_>>().join(" · ");
    let mut buttons = Vec::new();
    if network.connected {
        buttons.push(RowButton { label: "Disconnect", command: Command::WifiDisconnect(network.ssid.clone()) });
    }
    if network.saved {
        buttons.push(RowButton { label: "Forget", command: Command::WifiForget(network.ssid.clone()) });
    }
    let primary = match (network.connected, network.saved || !network.secured) {
        (true, _) => None,
        (false, true) => Some(Command::WifiConnect(network.ssid.clone())),
        (false, false) => Some(Command::WifiPrompt(network.ssid.clone())),
    };
    Row {
        kind: RowKind::Item,
        key: network.ssid.clone(),
        icon: network.signal_icon(),
        title: network.ssid.clone(),
        detail,
        details: wifi_details(network),
        reveals_password: network.has_stored_password(),
        highlighted: network.connected,
        primary,
        buttons,
    }
}

fn bluetooth_rows(bluetooth: &BluetoothState) -> Vec<Row> {
    let (mine, nearby): (Vec<&Device>, Vec<&Device>) = bluetooth.devices.iter().partition(|device| device.paired);
    let mut rows = Vec::new();
    for (title, devices) in [("My devices", mine), ("Nearby devices", nearby)] {
        if devices.is_empty() {
            continue;
        }
        rows.push(Row::section(title));
        rows.extend(devices.into_iter().map(bluetooth_row));
    }
    rows
}

fn bluetooth_details(device: &Device) -> Vec<(String, String)> {
    let yes_no = |value: bool| if value { "Yes" } else { "No" };
    let status = match (device.paired, device.connected) {
        (true, true) => "Paired · connected",
        (true, false) => "Paired · not connected",
        _ => "Not paired",
    };
    let mut details = vec![pair("Type", device.kind()), pair("Status", status)];
    if let Some(percent) = device.info.battery_percent {
        details.push(pair("Battery", format!("{percent}%")));
    }
    if let Some(dbm) = device.info.rssi_dbm {
        details.push(pair("Signal", format!("{dbm} dBm")));
    }
    if device.paired {
        details.push(pair("Trusted", yes_no(device.info.trusted)));
    }
    if device.info.blocked {
        details.push(pair("Blocked", "Yes"));
    }
    if !device.info.services.is_empty() {
        details.push(pair("Services", device.services_label()));
    }
    details.push(pair("Address", device.address.as_str()));
    details
}

fn bluetooth_row(device: &Device) -> Row {
    let address = device.address.clone();
    let (state, primary, buttons) = match (device.paired, device.connected) {
        (true, true) => (
            "Connected",
            None,
            vec![
                RowButton { label: "Disconnect", command: Command::BluetoothDisconnect(address.clone()) },
                RowButton { label: "Remove", command: Command::BluetoothRemove(address.clone()) },
            ],
        ),
        (true, false) => (
            "Paired",
            Some(Command::BluetoothConnect(address.clone())),
            vec![RowButton { label: "Remove", command: Command::BluetoothRemove(address.clone()) }],
        ),
        (false, _) => ("Click to pair", Some(Command::BluetoothPair(address.clone())), Vec::new()),
    };
    let battery = device.info.battery_percent.map(|percent| format!("{percent}% battery"));
    let kind = device.paired.then(|| device.kind().to_owned());
    let detail = [Some(state.to_owned()), kind, battery].into_iter().flatten().collect::<Vec<_>>().join(" · ");
    Row {
        kind: RowKind::Item,
        key: address,
        icon: device.icon(),
        title: device.name.clone(),
        detail,
        details: bluetooth_details(device),
        reveals_password: false,
        highlighted: device.connected,
        primary,
        buttons,
    }
}

impl Model {
    /// The clear-text password if it belongs to `key`.
    pub fn revealed_for(&self, key: &str) -> Option<&str> {
        self.revealed.as_ref().filter(|(ssid, _)| ssid == key).map(|(_, password)| password.as_str())
    }
}

impl Prompt {
    pub fn insert(&mut self, text: &str) {
        self.password.extend(text.chars().filter(|c| !c.is_control()));
    }

    pub fn backspace(&mut self) {
        self.password.pop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn network(ssid: &str, connected: bool, saved: bool, secured: bool) -> Network {
        Network { ssid: ssid.to_owned(), signal: 60, secured, connected, saved, ..Network::default() }
    }

    #[test]
    fn unsaved_secured_network_prompts_for_password() {
        let row = wifi_row(&network("Cafe", false, false, true));
        assert_eq!(row.primary, Some(Command::WifiPrompt("Cafe".to_owned())));
    }

    #[test]
    fn connected_network_offers_disconnect_and_forget() {
        let row = wifi_row(&network("Home", true, true, true));
        assert_eq!(row.primary, None);
        let labels: Vec<_> = row.buttons.iter().map(|b| b.label).collect();
        assert_eq!(labels, ["Disconnect", "Forget"]);
    }

    #[test]
    fn bluetooth_groups_paired_before_nearby() {
        let device = |name: &str, paired: bool| Device { address: name.to_owned(), name: name.to_owned(), paired, ..Device::default() };
        let state = BluetoothState { powered: true, devices: vec![device("a", false), device("b", true)] };
        let titles: Vec<_> = bluetooth_rows(&state).into_iter().map(|row| row.title).collect();
        assert_eq!(titles, ["My devices", "b", "Nearby devices", "a"]);
    }

    #[test]
    fn wifi_row_summarises_security_and_band() {
        let network = Network { frequency_mhz: 5180, security: "WPA2".to_owned(), ..network("Home", true, true, true) };
        let row = wifi_row(&network);
        assert_eq!(row.detail, "Connected · WPA2");
        assert!(row.details.iter().any(|(label, value)| label == "Security" && value == "WPA2"));
    }

    #[test]
    fn toggling_expansion_is_exclusive() {
        let mut model = Model::new(Page::Wifi);
        model.toggle_expanded("a");
        model.toggle_expanded("b");
        assert_eq!(model.expanded.as_deref(), Some("b"));
        model.toggle_expanded("b");
        assert_eq!(model.expanded, None);
    }

    #[test]
    fn prompt_editing_ignores_control_characters() {
        let mut prompt = Prompt::default();
        prompt.insert("ab\n\tc");
        prompt.backspace();
        assert_eq!(prompt.password, "ab");
    }
}
