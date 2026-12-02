//! Battery, Wi-Fi and Bluetooth state shown in the top bar.
//! Battery and Wi-Fi are read from sysfs / procfs; Wi-Fi refreshes both on the minute tick and
//! immediately on NetworkManager D-Bus signals, while Bluetooth is tracked reactively via BlueZ.

use std::fs;
use std::path::Path;

const POWER_SUPPLY_DIR: &str = "/sys/class/power_supply";
const NET_DIR: &str = "/sys/class/net";
const WIRELESS_STATS: &str = "/proc/net/wireless";
const BATTERY_PREFIX: &str = "BAT";
const MAX_LINK_QUALITY: f32 = 70.0;
const MAX_PERCENT: u8 = 100;
const WIRELESS_HEADER_LINES: usize = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Battery {
    pub percent: u8,
    pub charging: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Wifi {
    /// No wireless interface.
    Absent,
    Disconnected,
    /// Link quality in percent.
    Connected(u8),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bluetooth {
    Off,
    On,
    Connected,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Status {
    pub battery: Option<Battery>,
    pub wifi: Wifi,
    pub bluetooth: Bluetooth,
}

pub fn read() -> Status {
    Status { battery: read_battery(), wifi: read_wifi(), bluetooth: Bluetooth::Off }
}

fn read_trimmed(path: &Path) -> Option<String> {
    fs::read_to_string(path).ok().map(|content| content.trim().to_owned())
}

fn read_battery() -> Option<Battery> {
    let entry = fs::read_dir(POWER_SUPPLY_DIR)
        .ok()?
        .flatten()
        .find(|entry| entry.file_name().to_string_lossy().starts_with(BATTERY_PREFIX))?;
    let percent = read_trimmed(&entry.path().join("capacity"))?.parse::<u8>().ok()?.min(MAX_PERCENT);
    let charging = read_trimmed(&entry.path().join("status")).is_some_and(|status| status == "Charging");
    Some(Battery { percent, charging })
}

pub fn read_wifi() -> Wifi {
    let Some(interface) = wireless_interfaces().into_iter().next() else { return Wifi::Absent };
    let is_up = read_trimmed(&Path::new(NET_DIR).join(&interface).join("operstate")).is_some_and(|state| state == "up");
    if !is_up {
        return Wifi::Disconnected;
    }
    let stats = fs::read_to_string(WIRELESS_STATS).unwrap_or_default();
    Wifi::Connected(parse_link_quality(&stats, &interface).unwrap_or(0))
}

fn wireless_interfaces() -> Vec<String> {
    let Ok(entries) = fs::read_dir(NET_DIR) else { return Vec::new() };
    entries
        .flatten()
        .filter(|entry| entry.path().join("wireless").exists())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect()
}

/// `/proc/net/wireless` row: `wlan0: 0000   59.  -51.  -256 ...` (third column = link quality out of 70).
fn parse_link_quality(stats: &str, interface: &str) -> Option<u8> {
    let row = stats.lines().skip(WIRELESS_HEADER_LINES).find_map(|line| {
        let (name, values) = line.split_once(':')?;
        (name.trim() == interface).then_some(values)
    })?;
    let quality: f32 = row.split_whitespace().nth(1)?.trim_end_matches('.').parse().ok()?;
    Some((quality / MAX_LINK_QUALITY * f32::from(MAX_PERCENT)).clamp(0.0, f32::from(MAX_PERCENT)) as u8)
}

pub fn wifi_icon_name(wifi: Wifi) -> Option<&'static str> {
    match wifi {
        Wifi::Absent => None,
        Wifi::Disconnected => Some("network-wireless-offline-symbolic"),
        Wifi::Connected(0..20) => Some("network-wireless-signal-none-symbolic"),
        Wifi::Connected(20..45) => Some("network-wireless-signal-weak-symbolic"),
        Wifi::Connected(45..65) => Some("network-wireless-signal-ok-symbolic"),
        Wifi::Connected(65..85) => Some("network-wireless-signal-good-symbolic"),
        Wifi::Connected(_) => Some("network-wireless-signal-excellent-symbolic"),
    }
}

pub fn bluetooth_icon_name(bluetooth: Bluetooth) -> Option<&'static str> {
    match bluetooth {
        Bluetooth::Off => None,
        Bluetooth::On | Bluetooth::Connected => Some("bluetooth-active-symbolic"),
    }
}

pub fn battery_icon_name(battery: Battery) -> String {
    let level = (f32::from(battery.percent) / 10.0).round() as u32 * 10;
    let suffix = if battery.charging && level < 100 { "-charging" } else { "" };
    format!("battery-level-{level}{suffix}-symbolic")
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "Inter-| sta-|   Quality        |   Discarded packets\n face | tus | link level noise |  nwid\n wlan0: 0000   59.  -51.  -256        0\n";

    #[test]
    fn parses_link_quality_percent() {
        assert_eq!(parse_link_quality(SAMPLE, "wlan0"), Some(84));
        assert_eq!(parse_link_quality(SAMPLE, "wlan1"), None);
    }

    #[test]
    fn battery_icon_rounds_to_ten_steps() {
        assert_eq!(battery_icon_name(Battery { percent: 47, charging: true }), "battery-level-50-charging-symbolic");
        assert_eq!(battery_icon_name(Battery { percent: 100, charging: true }), "battery-level-100-symbolic");
    }
}
