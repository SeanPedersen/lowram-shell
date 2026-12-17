//! Settings state, the row model derived from it, and text-field editing. Pure: no Wayland, no I/O.

use crate::autostart::{AutostartState, Entry, Source};
use crate::bluetooth::{BluetoothState, Device};
use crate::power::{MANAGED_PROFILES, PowerProfile, PowerState};
use crate::wifi::{Network, WifiState};
use std::collections::VecDeque;

const LOG_HISTORY_LIMIT: usize = 50;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Wifi,
    Bluetooth,
    Power,
    Autostart,
}

pub const PAGES: [Page; 4] = [Page::Wifi, Page::Bluetooth, Page::Power, Page::Autostart];

impl Page {
    pub fn title(self) -> &'static str {
        match self {
            Page::Wifi => "Wi-Fi",
            Page::Bluetooth => "Bluetooth",
            Page::Power => "Power",
            Page::Autostart => "Auto-Start",
        }
    }

    pub fn icon(self) -> &'static str {
        match self {
            Page::Wifi => "network-wireless-symbolic",
            Page::Bluetooth => "bluetooth-active-symbolic",
            Page::Power => "power-profile-balanced-symbolic",
            Page::Autostart => "system-run-symbolic",
        }
    }

    /// Pages with an on/off switch in the header and a background scan.
    pub fn has_radio(self) -> bool {
        matches!(self, Page::Wifi | Page::Bluetooth)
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
    WifiSignIn,
    WifiForget(String),
    WifiEdit { uuid: String, name: String },
    BluetoothConnect(String),
    BluetoothDisconnect(String),
    BluetoothPair(String),
    BluetoothRemove(String),
    AutostartSetEnabled { source: Source, id: String, name: String, enabled: bool },
    UnitStart(String),
    UnitStop(String),
    PowerSetProfile(PowerProfile),
    PowerSetLidClose { profile: PowerProfile, stay_awake: bool },
}

#[derive(Clone, Debug, PartialEq)]
pub struct RowButton {
    pub label: &'static str,
    pub command: Command,
}

impl RowButton {
    pub fn icon(&self) -> Option<&'static str> {
        match self.command {
            Command::WifiEdit { .. } => Some("emblem-system-symbolic"),
            _ => None,
        }
    }
}

/// On/off switch at the right end of a row.
#[derive(Clone, Debug, PartialEq)]
pub struct RowSwitch {
    pub on: bool,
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
    /// Small symbol leading the detail line.
    pub detail_icon: Option<&'static str>,
    /// Label/value pairs shown when the row is expanded via its info button.
    pub details: Vec<(String, String)>,
    /// Adds a "Password" line to the details; the value is fetched on demand.
    pub reveals_password: bool,
    pub highlighted: bool,
    pub primary: Option<Command>,
    pub buttons: Vec<RowButton>,
    pub switch: Option<RowSwitch>,
}

impl Row {
    fn section(title: &str) -> Self {
        Self {
            kind: RowKind::Section,
            key: title.to_owned(),
            icon: "",
            detail_icon: None,
            title: title.to_owned(),
            detail: String::new(),
            details: Vec::new(),
            reveals_password: false,
            highlighted: false,
            primary: None,
            buttons: Vec::new(),
            switch: None,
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
    RowSwitch(usize),
    Reveal(usize),
    Copy(usize),
    PromptField,
    PromptReveal,
    PromptConnect,
    PromptCancel,
    ToggleLogs,
    CopyLogs,
}

/// Inline password entry under one Wi-Fi row. The typed text lives only here and is moved
/// out on submit, so a later attempt always starts from an empty field.
#[derive(Debug, Default)]
pub struct Prompt {
    pub ssid: String,
    pub password: String,
    /// Eye toggle: show the typed characters instead of dots.
    pub show_password: bool,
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
    pub power: Option<PowerState>,
    pub autostart: Option<AutostartState>,
    /// systemd units listed this session; they stay listed after being disabled.
    pub listed_units: Vec<String>,
    pub scroll: [f32; PAGES.len()],
    pub scanning: [bool; PAGES.len()],
    pub prompt: Option<Prompt>,
    /// SSID of the Wi-Fi connection attempt in flight; NetworkManager runs one at a time.
    pub wifi_connecting: Option<String>,
    /// Key of the row whose details are open (one at a time).
    pub expanded: Option<String>,
    /// SSID and password currently shown in clear text.
    pub revealed: Option<(String, String)>,
    pub status: Option<Status>,
    pub logs: VecDeque<String>,
    pub logs_open: bool,
    pub log_scroll: f32,
    pub logs_copied: bool,
    pub hover: Option<Hit>,
    pub pressed: Option<Hit>,
}

impl Model {
    pub fn new(page: Page) -> Self {
        Self {
            page,
            wifi: None,
            bluetooth: None,
            power: None,
            autostart: None,
            listed_units: Vec::new(),
            scroll: [0.0; PAGES.len()],
            scanning: [false; PAGES.len()],
            prompt: None,
            wifi_connecting: None,
            expanded: None,
            revealed: None,
            status: None,
            logs: VecDeque::new(),
            logs_open: false,
            log_scroll: 0.0,
            logs_copied: false,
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
        self.logs_open = false;
    }

    pub fn toggle_expanded(&mut self, key: &str) {
        self.revealed = None;
        self.expanded = if self.expanded.as_deref() == Some(key) { None } else { Some(key.to_owned()) };
    }

    /// Pages without a radio count as always on.
    pub fn radio_enabled(&self) -> bool {
        match self.page {
            Page::Wifi => self.wifi.as_ref().is_some_and(|wifi| wifi.enabled),
            Page::Bluetooth => self.bluetooth.as_ref().is_some_and(|bluetooth| bluetooth.powered),
            Page::Power | Page::Autostart => true,
        }
    }

    pub fn page_loaded(&self) -> bool {
        match self.page {
            Page::Wifi => self.wifi.is_some(),
            Page::Bluetooth => self.bluetooth.is_some(),
            Page::Power => self.power.is_some(),
            Page::Autostart => self.autostart.is_some(),
        }
    }

    pub fn rows(&self) -> Vec<Row> {
        match self.page {
            Page::Wifi => self.wifi.as_ref().map(wifi_rows).unwrap_or_default(),
            Page::Bluetooth => self.bluetooth.as_ref().map(bluetooth_rows).unwrap_or_default(),
            Page::Power => self.power.as_ref().map(power_rows).unwrap_or_default(),
            Page::Autostart => self.autostart.as_ref().map(|state| autostart_rows(state, &self.listed_units)).unwrap_or_default(),
        }
    }

    /// Stores fresh autostart state and remembers which systemd units are listed.
    pub fn set_autostart(&mut self, state: AutostartState) {
        let shown = state.entries.iter().filter(|entry| entry.source == Source::Systemd && (entry.enabled || entry.user_defined));
        for entry in shown {
            if !self.listed_units.contains(&entry.id) {
                self.listed_units.push(entry.id.clone());
            }
        }
        self.autostart = Some(state);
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
            (Page::Power, _) => Some("No power profiles available"),
            (Page::Autostart, _) => Some("Nothing starts automatically"),
        }
        .filter(|_| self.rows().is_empty())
    }

    pub fn set_status(&mut self, text: impl Into<String>, is_error: bool) {
        self.set_status_with_details(text, is_error, "");
    }

    pub fn set_status_with_details(&mut self, text: impl Into<String>, is_error: bool, details: &str) {
        let text = text.into();
        let summary = text.lines().next().unwrap_or_default().to_owned();
        let details = details.trim();
        let entry = if details.is_empty() || details == text {
            text
        } else {
            format!("{text}\n{details}")
        };
        if self.logs.len() == LOG_HISTORY_LIMIT {
            self.logs.pop_back();
        }
        self.logs.push_front(entry);
        self.logs_copied = false;
        self.status = Some(Status { text: summary, is_error });
    }

    pub fn scroll_offset(&mut self) -> &mut f32 {
        if self.logs_open { &mut self.log_scroll } else { &mut self.scroll[self.page.index()] }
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
        (true, _) if network.needs_sign_in => "Sign-in required",
        (true, _) => "Connected",
        (_, true) => "Saved",
        _ => "Available",
    };
    let security = network.security_short();
    // The connected row shares its width with two buttons; its band is in the details.
    let band = network.band().filter(|_| !network.connected);
    let detail = [Some(state), Some(security.as_str()), band].into_iter().flatten().collect::<Vec<_>>().join(" · ");
    let mut buttons = Vec::new();
    if network.needs_sign_in {
        buttons.push(RowButton { label: "Sign in", command: Command::WifiSignIn });
    }
    if network.connected {
        buttons.push(RowButton { label: "Disconnect", command: Command::WifiDisconnect(network.ssid.clone()) });
    }
    // A third button would squeeze out the title; Forget returns after signing in.
    if network.saved && !network.needs_sign_in {
        buttons.push(RowButton { label: "Forget", command: Command::WifiForget(network.ssid.clone()) });
    }
    if let Some(uuid) = &network.profile_uuid {
        buttons.push(RowButton {
            label: "Connection settings",
            command: Command::WifiEdit { uuid: uuid.clone(), name: network.ssid.clone() },
        });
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
        detail_icon: Some(network.lock_icon()),
        title: network.ssid.clone(),
        detail,
        details: wifi_details(network),
        reveals_password: network.has_stored_password(),
        highlighted: network.connected,
        primary,
        buttons,
        switch: None,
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
        detail_icon: None,
        title: device.name.clone(),
        detail,
        details: bluetooth_details(device),
        reveals_password: false,
        highlighted: device.connected,
        primary,
        buttons,
        switch: None,
    }
}

fn power_rows(state: &PowerState) -> Vec<Row> {
    let mut rows = Vec::with_capacity(MANAGED_PROFILES.len() * 3);
    for profile in MANAGED_PROFILES {
        rows.push(Row::section(profile.label()));
        rows.push(power_profile_row(state, profile));
        rows.push(power_lid_row(state, profile));
    }
    rows
}

fn power_profile_row(state: &PowerState, profile: PowerProfile) -> Row {
    let active = state.is_active(profile);
    let detail = if active { "Active" } else { "Click to activate" };
    let primary = (!active).then_some(Command::PowerSetProfile(profile));
    let buttons = if active {
        Vec::new()
    } else {
        vec![RowButton { label: "Activate", command: Command::PowerSetProfile(profile) }]
    };
    Row {
        kind: RowKind::Item,
        key: format!("power:profile:{}", profile.id()),
        icon: profile.icon(),
        detail_icon: None,
        title: profile.label().to_owned(),
        detail: detail.to_owned(),
        details: Vec::new(),
        reveals_password: false,
        highlighted: active,
        primary,
        buttons,
        switch: None,
    }
}

fn power_lid_row(state: &PowerState, profile: PowerProfile) -> Row {
    let active = state.is_active(profile);
    let stays_awake = state.config.lid_action(profile).stays_awake();
    let ac_override = profile == PowerProfile::Performance && state.ac_lid_ignored_by_logind && !stays_awake;
    let detail = match (stays_awake, ac_override) {
        (true, _) => "Machine stays active when lid is closed",
        (false, true) => "Suspends on battery · AC stays awake (logind.conf)",
        (false, false) => "Suspends when lid is closed",
    };
    let status = match (active, stays_awake) {
        (true, true) => "Active · lid-switch inhibitor held by topbar",
        (false, true) => "Applies when this profile is active",
        (_, false) => "Uses systemd-logind default",
    };
    let mut details = vec![
        pair("Profile", profile.label()),
        pair("Lid closed", if stays_awake { "Stay awake" } else { "Suspend" }),
        pair("Status", status),
    ];
    if ac_override {
        details.push(pair("AC override", "/etc/systemd/logind.conf.d ignores lid close on AC"));
    }
    let command = Command::PowerSetLidClose { profile, stay_awake: !stays_awake };
    Row {
        kind: RowKind::Item,
        key: format!("power:lid:{}", profile.id()),
        icon: "computer-symbolic",
        detail_icon: None,
        title: "Stay awake when lid is closed".to_owned(),
        detail: detail.to_owned(),
        details,
        reveals_password: false,
        highlighted: false,
        primary: None,
        buttons: Vec::new(),
        switch: Some(RowSwitch { on: stays_awake, command }),
    }
}

const XDG_INACTIVE_NOTE: &str = "not run in this session";

fn source_title(source: Source) -> &'static str {
    match source {
        Source::Labwc => "labwc autostart",
        Source::Systemd => "systemd user units",
        Source::Xdg => "XDG autostart",
    }
}

fn source_icon(source: Source) -> &'static str {
    match source {
        Source::Systemd => "applications-system-symbolic",
        Source::Labwc | Source::Xdg => "application-x-executable-symbolic",
    }
}

/// Grouped by source; systemd lists enabled, user-defined and already-listed units only
/// (packages ship dozens of disabled units that are not autostart candidates).
fn autostart_rows(state: &AutostartState, listed_units: &[String]) -> Vec<Row> {
    let shown = |entry: &&Entry| entry.source != Source::Systemd || entry.enabled || entry.user_defined || listed_units.contains(&entry.id);
    let xdg_title = if state.xdg_active { source_title(Source::Xdg).to_owned() } else { format!("{} · {XDG_INACTIVE_NOTE}", source_title(Source::Xdg)) };
    let mut rows = Vec::new();
    for (source, title) in [(Source::Labwc, source_title(Source::Labwc).to_owned()), (Source::Systemd, source_title(Source::Systemd).to_owned()), (Source::Xdg, xdg_title)] {
        let entries: Vec<&Entry> = state.entries.iter().filter(|entry| entry.source == source).filter(shown).collect();
        if entries.is_empty() {
            continue;
        }
        rows.push(Row::section(&title));
        rows.extend(entries.into_iter().map(autostart_row));
    }
    rows
}

fn running_label(entry: &Entry) -> String {
    match (entry.source, entry.running) {
        (Source::Systemd, _) => capitalized(&entry.unit_state),
        (_, true) => "Running".to_owned(),
        (_, false) => "Not running".to_owned(),
    }
}

fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map(|first| first.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

fn autostart_details(entry: &Entry) -> Vec<(String, String)> {
    let command_label = if entry.source == Source::Systemd { "Unit" } else { "Command" };
    let mut details = vec![pair("Source", source_title(entry.source)), pair(command_label, entry.command.as_str())];
    if !entry.description.is_empty() {
        details.push(pair("Description", entry.description.as_str()));
    }
    details.push(pair("Starts at login", if entry.enabled { "Yes" } else { "No" }));
    details.push(pair("State", running_label(entry)));
    if let Some(restriction) = &entry.desktop_restriction {
        details.push(pair("Desktop", restriction.as_str()));
    }
    if !entry.path.is_empty() {
        details.push(pair("File", entry.path.as_str()));
    }
    details
}

fn autostart_row(entry: &Entry) -> Row {
    let summary = if entry.description.is_empty() { &entry.command } else { &entry.description };
    let detail = [Some(running_label(entry)), entry.desktop_restriction.clone(), Some(summary.clone())].into_iter().flatten().collect::<Vec<_>>().join(" · ");
    let buttons = match (entry.source, entry.running) {
        (Source::Systemd, true) => vec![RowButton { label: "Stop", command: Command::UnitStop(entry.id.clone()) }],
        (Source::Systemd, false) => vec![RowButton { label: "Start", command: Command::UnitStart(entry.id.clone()) }],
        _ => Vec::new(),
    };
    let toggle = Command::AutostartSetEnabled { source: entry.source, id: entry.id.clone(), name: entry.name.clone(), enabled: !entry.enabled };
    Row {
        kind: RowKind::Item,
        key: format!("{:?}:{}", entry.source, entry.id),
        icon: source_icon(entry.source),
        detail_icon: None,
        title: entry.name.clone(),
        detail,
        details: autostart_details(entry),
        reveals_password: false,
        highlighted: false,
        primary: None,
        buttons,
        switch: Some(RowSwitch { on: entry.enabled, command: toggle }),
    }
}

impl Model {
    /// The clear-text password if it belongs to `key`.
    pub fn revealed_for(&self, key: &str) -> Option<&str> {
        self.revealed.as_ref().filter(|(ssid, _)| ssid == key).map(|(_, password)| password.as_str())
    }
}

impl Prompt {
    pub fn new(ssid: &str) -> Self {
        Self { ssid: ssid.to_owned(), ..Self::default() }
    }

    pub fn insert(&mut self, text: &str) {
        self.password.extend(text.chars().filter(|c| !c.is_control()));
    }

    pub fn backspace(&mut self) {
        self.password.pop();
    }
}

/// Password prompt lifecycle. Invariant: keystrokes only reach a prompt that is on screen
/// and not waiting for its connection, and a prompt never outlives its network row.
impl Model {
    fn listed_network(&self, ssid: &str) -> Option<&Network> {
        self.wifi.as_ref()?.networks.iter().find(|network| network.ssid == ssid)
    }

    /// Personal-security networks that are not connected; 802.1X needs more than a password.
    fn accepts_password(&self, ssid: &str) -> bool {
        self.listed_network(ssid).is_some_and(|network| network.secured && !network.connected && !network.security.contains("802.1X"))
    }

    pub fn open_prompt(&mut self, ssid: &str) {
        self.prompt = Some(Prompt::new(ssid));
        self.status = None;
    }

    pub fn prompt_waiting(&self) -> bool {
        self.prompt.as_ref().is_some_and(|prompt| self.wifi_connecting.as_deref() == Some(prompt.ssid.as_str()))
    }

    /// The prompt keystrokes may edit: on the Wi-Fi page, its row listed, not connecting.
    pub fn editable_prompt(&mut self) -> Option<&mut Prompt> {
        let editable = self.page == Page::Wifi
            && !self.prompt_waiting()
            && self.prompt.as_ref().is_some_and(|prompt| self.listed_network(&prompt.ssid).is_some());
        if !editable {
            return None;
        }
        self.prompt.as_mut()
    }

    /// Validates and moves the typed password out (the field is empty afterwards).
    /// Returns the SSID and password to connect with, or a message to show instead.
    pub fn submit_prompt(&mut self) -> Result<(String, String), String> {
        if let Some(ssid) = &self.wifi_connecting {
            return Err(format!("Still connecting to {ssid}…"));
        }
        let Some(prompt) = self.prompt.as_ref() else { return Err("No password prompt open".to_owned()) };
        let Some(network) = self.listed_network(&prompt.ssid) else { return Err(format!("{} is out of range", prompt.ssid)) };
        if let Some(problem) = crate::wifi::password_problem(&network.security, &prompt.password) {
            return Err(problem.to_owned());
        }
        let prompt = self.prompt.as_mut().expect("checked above");
        let password = std::mem::take(&mut prompt.password);
        let ssid = prompt.ssid.clone();
        self.wifi_connecting = Some(ssid.clone());
        Ok((ssid, password))
    }

    /// New scan results: a prompt whose network vanished is dropped (unless still connecting),
    /// so no hidden prompt keeps collecting keystrokes.
    pub fn set_wifi(&mut self, state: WifiState) {
        self.wifi = Some(state);
        let orphaned = self.prompt.as_ref().is_some_and(|prompt| self.listed_network(&prompt.ssid).is_none());
        if orphaned && !self.prompt_waiting() {
            self.prompt = None;
        }
    }

    pub fn wifi_connected(&mut self, ssid: &str) {
        self.wifi_connecting = None;
        if self.prompt.as_ref().is_some_and(|prompt| prompt.ssid == ssid) {
            self.prompt = None;
        }
    }

    /// Re-arms an open prompt for this network with an empty field; a saved network whose key
    /// was rejected gets a fresh prompt, unless the user is already typing for another one.
    pub fn wifi_failed(&mut self, ssid: &str, wrong_password: bool) {
        self.wifi_connecting = None;
        if let Some(prompt) = &mut self.prompt {
            if prompt.ssid == ssid {
                prompt.password.clear();
            }
            return;
        }
        if wrong_password && self.accepts_password(ssid) {
            self.prompt = Some(Prompt::new(ssid));
        }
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
    fn saved_network_gear_identifies_the_profile_by_uuid() {
        let network = Network {
            profile_uuid: Some("home-uuid".to_owned()),
            ..network("Home", true, true, true)
        };
        let row = wifi_row(&network);
        let gear = row.buttons.iter().find(|button| button.icon().is_some()).expect("profile gear");
        assert_eq!(gear.command, Command::WifiEdit { uuid: "home-uuid".into(), name: "Home".into() });
    }

    #[test]
    fn status_summary_keeps_full_diagnostics_in_session_history() {
        let mut model = Model::new(Page::Wifi);
        model.set_status_with_details("Could not connect", true, "Error: association failed\nDevice timed out");
        assert_eq!(model.status.as_ref().unwrap().text, "Could not connect");
        model.switch_page(Page::Power);
        assert_eq!(model.logs[0], "Could not connect\nError: association failed\nDevice timed out");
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
    fn autostart_keeps_disabled_units_only_once_listed() {
        let entry = |source, id: &str, enabled| Entry {
            source,
            id: id.to_owned(),
            name: id.to_owned(),
            command: id.to_owned(),
            description: String::new(),
            path: String::new(),
            enabled,
            running: false,
            unit_state: "inactive".to_owned(),
            desktop_restriction: None,
            user_defined: false,
        };
        let state = AutostartState {
            entries: vec![entry(Source::Labwc, "dock", false), entry(Source::Systemd, "a.service", false), entry(Source::Systemd, "b.service", true)],
            xdg_active: false,
        };
        let titles = |listed: &[String]| autostart_rows(&state, listed).into_iter().map(|row| row.title).collect::<Vec<_>>();
        assert_eq!(titles(&[]), ["labwc autostart", "dock", "systemd user units", "b.service"]);
        assert_eq!(titles(&["a.service".to_owned()]), ["labwc autostart", "dock", "systemd user units", "a.service", "b.service"]);
    }

    fn wifi_model(networks: Vec<Network>) -> Model {
        let mut model = Model::new(Page::Wifi);
        model.set_wifi(WifiState { enabled: true, networks });
        model
    }

    fn secured(ssid: &str) -> Network {
        Network { security: "WPA2".to_owned(), ..network(ssid, false, false, true) }
    }

    fn type_password(model: &mut Model, text: &str) {
        model.editable_prompt().expect("prompt editable").insert(text);
    }

    #[test]
    fn failed_attempt_leaves_an_empty_field_for_the_next_password() {
        let mut model = wifi_model(vec![secured("Cafe")]);
        model.open_prompt("Cafe");
        type_password(&mut model, "wrongpass1");
        assert_eq!(model.submit_prompt(), Ok(("Cafe".to_owned(), "wrongpass1".to_owned())));
        assert!(model.editable_prompt().is_none(), "no typing while connecting");
        model.wifi_failed("Cafe", true);
        type_password(&mut model, "rightpass2");
        assert_eq!(model.submit_prompt(), Ok(("Cafe".to_owned(), "rightpass2".to_owned())));
        model.wifi_connected("Cafe");
        assert!(model.prompt.is_none() && model.wifi_connecting.is_none());
    }

    #[test]
    fn submit_is_refused_while_connecting_or_invalid() {
        let mut model = wifi_model(vec![secured("Cafe"), secured("Bar")]);
        model.open_prompt("Cafe");
        type_password(&mut model, "short");
        assert!(model.submit_prompt().is_err());
        assert_eq!(model.prompt.as_ref().map(|p| p.password.as_str()), Some("short"), "kept for correction");
        type_password(&mut model, "enough");
        assert!(model.submit_prompt().is_ok());
        model.open_prompt("Bar");
        type_password(&mut model, "barpassword");
        assert_eq!(model.submit_prompt(), Err("Still connecting to Cafe…".to_owned()));
    }

    #[test]
    fn prompt_of_a_vanished_network_is_dropped() {
        let mut model = wifi_model(vec![secured("Cafe")]);
        model.open_prompt("Cafe");
        type_password(&mut model, "secret12");
        model.set_wifi(WifiState { enabled: true, networks: Vec::new() });
        assert!(model.prompt.is_none());
        assert!(model.editable_prompt().is_none());
    }

    #[test]
    fn rejected_saved_key_asks_for_the_password() {
        let saved = Network { saved: true, ..secured("Home") };
        let mut model = wifi_model(vec![saved, secured("Cafe")]);
        model.wifi_connecting = Some("Home".to_owned());
        model.wifi_failed("Home", true);
        assert_eq!(model.prompt.as_ref().map(|p| p.ssid.as_str()), Some("Home"));
        model.open_prompt("Cafe");
        model.wifi_failed("Home", true);
        assert_eq!(model.prompt.as_ref().map(|p| p.ssid.as_str()), Some("Cafe"), "does not steal the open prompt");
    }

    #[test]
    fn enterprise_networks_are_not_reprompted() {
        let enterprise = Network { saved: true, security: "WPA2 802.1X".to_owned(), ..secured("Work") };
        let mut model = wifi_model(vec![enterprise]);
        model.wifi_failed("Work", true);
        assert!(model.prompt.is_none());
    }

    #[test]
    fn prompt_editing_ignores_control_characters() {
        let mut prompt = Prompt::default();
        prompt.insert("ab\n\tc");
        prompt.backspace();
        assert_eq!(prompt.password, "ab");
    }

    #[test]
    fn power_rows_show_both_profiles_and_per_profile_lid_switches() {
        let state = PowerState {
            active_profile: "power-saver".to_owned(),
            config: crate::power::PowerConfig::default(),
            ac_lid_ignored_by_logind: true,
        };
        let rows = power_rows(&state);
        assert_eq!(rows.len(), 6);
        assert_eq!(rows[0].title, "Performance");
        assert!(!rows[1].highlighted);
        assert_eq!(rows[1].primary, Some(Command::PowerSetProfile(PowerProfile::Performance)));
        assert_eq!(rows[2].switch.as_ref().map(|s| s.on), Some(true));
        assert_eq!(rows[3].title, "Power Saver");
        assert!(rows[4].highlighted);
        assert_eq!(rows[4].primary, None);
        assert_eq!(rows[5].switch.as_ref().map(|s| s.on), Some(false));
    }
}
