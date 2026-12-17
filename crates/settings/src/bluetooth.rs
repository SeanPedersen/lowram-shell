//! Bluetooth backend over bluetoothctl: pure parsers plus thin command wrappers.

use crate::cmd::{self, CONNECT_TIMEOUT, QUICK_TIMEOUT};

const BLUETOOTHCTL: &str = "bluetoothctl";
const RFKILL: &str = "rfkill";
pub const SCAN_SECONDS: &str = "15";

/// Extra properties from `bluetoothctl info`; only read for paired devices.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DeviceInfo {
    /// BlueZ icon name, e.g. `audio-headset`.
    pub icon: String,
    pub trusted: bool,
    pub blocked: bool,
    pub battery_percent: Option<u8>,
    pub rssi_dbm: Option<i32>,
    pub services: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Device {
    pub address: String,
    pub name: String,
    pub paired: bool,
    pub connected: bool,
    pub info: DeviceInfo,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct BluetoothState {
    pub powered: bool,
    pub devices: Vec<Device>,
}

const KIND_BY_BLUEZ_ICON: [(&str, &str, &str); 8] = [
    ("audio-headset", "Headset", "audio-headset-symbolic"),
    ("audio-headphones", "Headphones", "audio-headphones-symbolic"),
    ("audio-card", "Speaker", "audio-speakers-symbolic"),
    ("input-keyboard", "Keyboard", "input-keyboard-symbolic"),
    ("input-mouse", "Mouse", "input-mouse-symbolic"),
    ("input-gaming", "Game controller", "input-gaming-symbolic"),
    ("phone", "Phone", "phone-symbolic"),
    ("computer", "Computer", "computer-symbolic"),
];
const DEFAULT_KIND: &str = "Device";
const DEFAULT_ICON: &str = "bluetooth-active-symbolic";
const MAX_LISTED_SERVICES: usize = 4;

impl Device {
    fn kind_entry(&self) -> Option<&'static (&'static str, &'static str, &'static str)> {
        KIND_BY_BLUEZ_ICON.iter().find(|(icon, ..)| *icon == self.info.icon)
    }

    pub fn kind(&self) -> &'static str {
        self.kind_entry().map_or(DEFAULT_KIND, |(_, kind, _)| kind)
    }

    /// Uses the BlueZ icon when known, else guesses from the name (unpaired devices have no info).
    pub fn icon(&self) -> &'static str {
        if let Some((.., icon)) = self.kind_entry() {
            return icon;
        }
        let name = self.name.to_lowercase();
        let has = |words: &[&str]| words.iter().any(|word| name.contains(word));
        match () {
            _ if has(&["headset", "buds", "airpods", "wh-", "tg-"]) => "audio-headset-symbolic",
            _ if has(&["headphone"]) => "audio-headphones-symbolic",
            _ if has(&["speaker", "soundbar", "boom", "jbl"]) => "audio-speakers-symbolic",
            _ if has(&["keyboard"]) => "input-keyboard-symbolic",
            _ if has(&["mouse", "mx master", "trackpad"]) => "input-mouse-symbolic",
            _ if has(&["controller", "gamepad", "dualsense", "xbox"]) => "input-gaming-symbolic",
            _ if has(&["phone", "pixel", "galaxy"]) => "phone-symbolic",
            _ => DEFAULT_ICON,
        }
    }

    /// Human-readable service names, deduplicated and capped.
    pub fn services_label(&self) -> String {
        let shown = self.info.services.iter().take(MAX_LISTED_SERVICES).cloned().collect::<Vec<_>>().join(", ");
        match self.info.services.len().saturating_sub(MAX_LISTED_SERVICES) {
            0 => shown,
            extra => format!("{shown} +{extra}"),
        }
    }
}

/// Input: `bluetoothctl info` output. Unknown or missing properties keep their defaults.
pub fn parse_info(output: &str) -> DeviceInfo {
    let mut info = DeviceInfo::default();
    for line in output.lines() {
        let Some((key, value)) = line.trim().split_once(": ") else { continue };
        match key {
            "Icon" => info.icon = value.to_owned(),
            "Trusted" => info.trusted = value == "yes",
            "Blocked" => info.blocked = value == "yes",
            "Battery Percentage" => {
                info.battery_percent = value.split(['(', ')']).nth(1).and_then(|percent| percent.parse().ok());
            }
            "RSSI" => info.rssi_dbm = value.split(['(', ')']).nth(1).and_then(|dbm| dbm.parse().ok()),
            "UUID" => {
                let name = value.split(" (").next().unwrap_or(value).trim_end_matches('.').trim().to_owned();
                if !name.is_empty() && !info.services.contains(&name) {
                    info.services.push(name);
                }
            }
            _ => {}
        }
    }
    info
}

/// Input: `Device AA:BB:.. Name` lines.
pub fn parse_devices(output: &str) -> Vec<(String, String)> {
    output
        .lines()
        .filter_map(|line| line.strip_prefix("Device "))
        .filter_map(|rest| rest.split_once(' '))
        .map(|(address, name)| (address.to_owned(), name.trim().to_owned()))
        .collect()
}

pub fn parse_powered(show_output: &str) -> bool {
    show_output.lines().any(|line| line.trim() == "Powered: yes")
}

/// Combines the three listings; paired devices first, then by name.
pub fn merge(all: &str, paired: &str, connected: &str) -> Vec<Device> {
    let paired = parse_devices(paired);
    let connected = parse_devices(connected);
    let mut devices: Vec<Device> = parse_devices(all)
        .into_iter()
        .filter(|(address, name)| name != address && !name.replace('-', ":").eq_ignore_ascii_case(address))
        .map(|(address, name)| Device {
            paired: paired.iter().any(|(a, _)| *a == address),
            connected: connected.iter().any(|(a, _)| *a == address),
            address,
            name,
            info: DeviceInfo::default(),
        })
        .collect();
    devices.sort_by(|a, b| {
        b.connected.cmp(&a.connected).then(b.paired.cmp(&a.paired)).then(a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    devices
}

pub fn read_state() -> BluetoothState {
    let powered = parse_powered(&cmd::read(BLUETOOTHCTL, &["show"]));
    if !powered {
        return BluetoothState { powered, devices: Vec::new() };
    }
    let all = cmd::read(BLUETOOTHCTL, &["devices"]);
    let paired = cmd::read(BLUETOOTHCTL, &["devices", "Paired"]);
    let connected = cmd::read(BLUETOOTHCTL, &["devices", "Connected"]);
    let mut devices = merge(&all, &paired, &connected);
    for device in devices.iter_mut().filter(|device| device.paired) {
        device.info = parse_info(&cmd::read(BLUETOOTHCTL, &["info", &device.address]));
    }
    BluetoothState { powered, devices }
}

pub fn set_powered(powered: bool) -> Result<(), String> {
    // Off is an rfkill soft block: systemd-rfkill restores it after a reboot, whereas BlueZ
    // forgets `power off` and powers the adapter up again on boot.
    if !powered {
        return outcome(cmd::run(RFKILL, &["block", "bluetooth"], None, QUICK_TIMEOUT));
    }
    // BlueZ cannot power a soft-blocked adapter. A failure here surfaces through `power on`.
    cmd::run(RFKILL, &["unblock", "bluetooth"], None, QUICK_TIMEOUT);
    outcome(cmd::run(BLUETOOTHCTL, &["power", "on"], None, QUICK_TIMEOUT))
}

/// Blocks for the scan duration; run on a worker thread.
pub fn scan() -> Result<(), String> {
    let timeout = std::time::Duration::from_secs(SCAN_SECONDS.parse().unwrap_or(15) + 2);
    outcome(cmd::run(BLUETOOTHCTL, &["--timeout", SCAN_SECONDS, "scan", "on"], None, timeout))
}

fn outcome(output: cmd::Output) -> Result<(), String> {
    let failed = !output.success || output.text.contains("Failed to");
    if !failed {
        return Ok(());
    }
    let details = output.text.trim();
    let reason = details.lines().find(|line| line.contains("Failed") || line.contains("rror"));
    match reason {
        Some(reason) if details.starts_with(reason) => Err(details.to_owned()),
        Some(reason) => Err(format!("{reason}\n{details}")),
        None if details.is_empty() => Err("Failed".to_owned()),
        None => Err(details.to_owned()),
    }
}

pub fn connect(address: &str) -> Result<(), String> {
    outcome(cmd::run(BLUETOOTHCTL, &["connect", address], None, CONNECT_TIMEOUT))
}

pub fn disconnect(address: &str) -> Result<(), String> {
    outcome(cmd::run(BLUETOOTHCTL, &["disconnect", address], None, QUICK_TIMEOUT))
}

/// Pairs, trusts (so it reconnects automatically) and connects.
pub fn pair(address: &str) -> Result<(), String> {
    outcome(cmd::run(BLUETOOTHCTL, &["pair", address], None, CONNECT_TIMEOUT))?;
    cmd::run(BLUETOOTHCTL, &["trust", address], None, QUICK_TIMEOUT);
    connect(address)
}

pub fn remove(address: &str) -> Result<(), String> {
    outcome(cmd::run(BLUETOOTHCTL, &["remove", address], None, QUICK_TIMEOUT))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merges_listings_and_hides_unnamed_devices() {
        let all = "Device AA:AA:AA:AA:AA:01 Zed\nDevice AA:AA:AA:AA:AA:02 Alpha\nDevice AA-AA-AA-AA-AA-03 AA-AA-AA-AA-AA-03\n";
        let paired = "Device AA:AA:AA:AA:AA:01 Zed\n";
        let devices = merge(all, paired, "Device AA:AA:AA:AA:AA:01 Zed\n");
        let names: Vec<_> = devices.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(names, ["Zed", "Alpha"]);
        assert!(devices[0].connected && devices[0].paired && !devices[1].paired);
    }

    #[test]
    fn reads_power_state() {
        assert!(parse_powered("Controller X\n\tPowered: yes\n"));
        assert!(!parse_powered("Controller X\n\tPowered: no\n"));
    }

    #[test]
    fn parses_device_info() {
        let output = "Device AA (public)\n\tIcon: audio-headset\n\tTrusted: yes\n\tBlocked: no\n\
            \tUUID: Audio Sink                (0000110b-0000-1000-8000-00805f9b34fb)\n\
            \tUUID: Advanced Audio Distribu.. (0000110d-0000-1000-8000-00805f9b34fb)\n\
            \tUUID: Audio Sink                (0000110b-0000-1000-8000-00805f9b34fb)\n\
            \tRSSI: 0xffffffc4 (-60)\n\tBattery Percentage: 0x50 (80)\n";
        let info = parse_info(output);
        assert_eq!(info.icon, "audio-headset");
        assert!(info.trusted && !info.blocked);
        assert_eq!(info.services, ["Audio Sink", "Advanced Audio Distribu"]);
        assert_eq!((info.rssi_dbm, info.battery_percent), (Some(-60), Some(80)));
        let device = Device { info, ..Device::default() };
        assert_eq!(device.kind(), "Headset");
    }
}
