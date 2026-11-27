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
            status: None,
            hover: None,
            pressed: None,
        }
    }

    pub fn switch_page(&mut self, page: Page) {
        self.page = page;
        self.prompt = None;
        self.status = None;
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

fn wifi_row(network: &Network) -> Row {
    let state = match (network.connected, network.saved, network.secured) {
        (true, ..) => "Connected",
        (_, true, _) => "Saved",
        (_, _, true) => "Secured",
        _ => "Open",
    };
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
        detail: format!("{state} · {}%", network.signal),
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

fn bluetooth_row(device: &Device) -> Row {
    let address = device.address.clone();
    let (detail, primary, buttons) = match (device.paired, device.connected) {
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
    Row {
        kind: RowKind::Item,
        key: address,
        icon: device.icon(),
        title: device.name.clone(),
        detail: detail.to_owned(),
        highlighted: device.connected,
        primary,
        buttons,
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
        Network { ssid: ssid.to_owned(), signal: 60, secured, connected, saved }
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
        let device = |name: &str, paired: bool| Device { address: name.to_owned(), name: name.to_owned(), paired, connected: false };
        let state = BluetoothState { powered: true, devices: vec![device("a", false), device("b", true)] };
        let titles: Vec<_> = bluetooth_rows(&state).into_iter().map(|row| row.title).collect();
        assert_eq!(titles, ["My devices", "b", "Nearby devices", "a"]);
    }

    #[test]
    fn prompt_editing_ignores_control_characters() {
        let mut prompt = Prompt::default();
        prompt.insert("ab\n\tc");
        prompt.backspace();
        assert_eq!(prompt.password, "ab");
    }
}
