//! System state readers and actions behind the quick-settings popover.
//!
//! Thin wrappers over wpctl, nmcli, bluetoothctl, rfkill, powerprofilesctl, upower and
//! systemctl. Readers are pure parsers over command output; writers are
//! fire-and-forget so the UI never blocks.

use std::io::Read;
use std::os::unix::process::CommandExt;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

const COMMAND_TIMEOUT: Duration = Duration::from_secs(2);
const POLL_INTERVAL: Duration = Duration::from_millis(5);
const SINK: &str = "@DEFAULT_AUDIO_SINK@";
const VOLUME_LIMIT: &str = "1.0";
const VOLUME_STEP_PERCENT: u32 = 5;
pub const MAX_VOLUME_PERCENT: f32 = 100.0;
const UPOWER_DISPLAY_DEVICE: &str = "/org/freedesktop/UPower/devices/DisplayDevice";
pub const PROFILE_CYCLE: [&str; 3] = ["balanced", "performance", "power-saver"];
const SETTINGS_PROGRAM: &str = "lowram-settings";
const SCREEN_LOCKERS: [&str; 4] = ["lowram-lock", "swaylock", "gtklock", "hyprlock"];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Volume {
    pub percent: u32,
    pub muted: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Toggle {
    pub enabled: bool,
    pub detail: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AudioSink {
    pub id: u32,
    pub name: String,
    pub is_default: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Battery {
    pub percent: u32,
    pub charging: bool,
}

#[derive(Clone, Debug)]
pub struct PowerAction {
    pub label: &'static str,
    pub icon: &'static str,
    pub command: Vec<String>,
    pub needs_confirmation: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    pub volume: Volume,
    pub sinks: Vec<AudioSink>,
    pub wifi: Toggle,
    pub bluetooth: Toggle,
    pub profile: String,
    pub profiles: Vec<&'static str>,
    pub battery: Option<Battery>,
}

fn read(program: &str, args: &[&str]) -> String {
    let spawned = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();
    let Ok(mut child) = spawned else { return String::new() };
    let deadline = Instant::now() + COMMAND_TIMEOUT;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => thread::sleep(POLL_INTERVAL),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return String::new();
            }
        }
    }
    let mut output = String::new();
    if let Some(mut stdout) = child.stdout.take() {
        let _ = stdout.read_to_string(&mut output);
    }
    output
}

/// Starts a detached process; a waiter thread reaps it so no zombie is left behind.
pub fn fire(command: &[&str]) {
    let Some((program, args)) = command.split_first() else { return };
    let spawned = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn();
    if let Ok(mut child) = spawned {
        thread::spawn(move || {
            let _ = child.wait();
        });
    }
}

pub fn read_volume() -> Volume {
    let output = read("wpctl", &["get-volume", SINK]); // "Volume: 0.45 [MUTED]"
    let parsed = output.split_whitespace().nth(1).and_then(|field| field.parse::<f32>().ok());
    match parsed {
        Some(fraction) => Volume {
            percent: (fraction * 100.0).round().max(0.0) as u32,
            muted: output.contains("[MUTED]"),
        },
        None => Volume { percent: 0, muted: true },
    }
}

pub fn set_volume(percent: u32) {
    fire(&["wpctl", "set-volume", SINK, &format!("{percent}%")]);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VolumeStep {
    Raise,
    Lower,
    ToggleMute,
}

impl VolumeStep {
    pub fn parse(word: &str) -> Option<Self> {
        match word {
            "raise" => Some(Self::Raise),
            "lower" => Some(Self::Lower),
            "mute" => Some(Self::ToggleMute),
            _ => None,
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            Self::Raise => "raise",
            Self::Lower => "lower",
            Self::ToggleMute => "mute",
        }
    }
}

/// Applies a media-key step synchronously and returns the resulting volume for the OSD.
pub fn step_volume(step: VolumeStep) -> Volume {
    let adjust = |delta: &str| {
        read("wpctl", &["set-volume", "-l", VOLUME_LIMIT, SINK, &format!("{VOLUME_STEP_PERCENT}%{delta}")])
    };
    match step {
        VolumeStep::Raise => {
            read("wpctl", &["set-mute", SINK, "0"]);
            adjust("+");
        }
        VolumeStep::Lower => {
            adjust("-");
        }
        VolumeStep::ToggleMute => {
            read("wpctl", &["set-mute", SINK, "toggle"]);
        }
    }
    read_volume()
}

/// Parses the `Sinks:` block of `wpctl status`, e.g. ` │  *   65. TG-116C   [vol: 0.67]`.
pub fn parse_sinks(status: &str) -> Vec<AudioSink> {
    let tree_decoration = |c: char| c.is_whitespace() || matches!(c, '│' | '├' | '└' | '─');
    let mut in_sinks = false;
    let mut sinks = Vec::new();
    for line in status.lines() {
        let body = line.trim_start_matches(tree_decoration);
        if body.starts_with("Sinks:") {
            in_sinks = true;
            continue;
        }
        if !in_sinks {
            continue;
        }
        if body.is_empty() {
            break;
        }
        let (is_default, entry) = match body.strip_prefix('*') {
            Some(rest) => (true, rest.trim_start()),
            None => (false, body),
        };
        let Some((id, rest)) = entry.split_once(". ") else { break };
        let Ok(id) = id.parse() else { break };
        let name = rest.rsplit_once(" [vol:").map_or(rest, |(name, _)| name).trim();
        sinks.push(AudioSink { id, name: name.to_owned(), is_default });
    }
    sinks
}

pub fn read_sinks() -> Vec<AudioSink> {
    parse_sinks(&read("wpctl", &["status"]))
}

/// The sink after the current default, wrapping around; `None` when there is nothing to switch to.
pub fn next_sink(sinks: &[AudioSink]) -> Option<&AudioSink> {
    if sinks.len() < 2 {
        return None;
    }
    let current = sinks.iter().position(|sink| sink.is_default).unwrap_or(sinks.len() - 1);
    sinks.get((current + 1) % sinks.len())
}

pub fn set_default_sink(id: u32) {
    fire(&["wpctl", "set-default", &id.to_string()]);
}

pub fn toggle_mute() {
    fire(&["wpctl", "set-mute", SINK, "toggle"]);
}

pub fn read_wifi() -> Toggle {
    if read("nmcli", &["radio", "wifi"]).trim() != "enabled" {
        return Toggle { enabled: false, detail: "Off".into() };
    }
    let active = read("nmcli", &["-t", "-f", "NAME,TYPE", "connection", "show", "--active"]);
    for line in active.lines() {
        let Some((name, kind)) = line.rsplit_once(':') else { continue };
        if kind == "802-11-wireless" {
            return Toggle { enabled: true, detail: name.replace("\\:", ":") };
        }
    }
    Toggle { enabled: true, detail: "Not connected".into() }
}

pub fn set_wifi(enabled: bool) {
    fire(&["nmcli", "radio", "wifi", if enabled { "on" } else { "off" }]);
}

pub fn read_bluetooth() -> Toggle {
    if !read("bluetoothctl", &["show"]).contains("Powered: yes") {
        return Toggle { enabled: false, detail: "Off".into() };
    }
    let listing = read("bluetoothctl", &["devices", "Connected"]);
    let devices: Vec<&str> = listing.lines().filter(|line| line.starts_with("Device ")).collect();
    let detail = match devices.as_slice() {
        [] => "On".to_owned(),
        [only] => only.splitn(3, ' ').nth(2).unwrap_or("On").to_owned(),
        many => format!("{} devices", many.len()),
    };
    Toggle { enabled: true, detail }
}

pub fn set_bluetooth(enabled: bool) {
    // Off is an rfkill soft block: systemd-rfkill restores it after a reboot, whereas BlueZ
    // forgets `power off` and powers the adapter up again on boot.
    if !enabled {
        fire(&["rfkill", "block", "bluetooth"]);
        return;
    }
    // BlueZ cannot power an rfkill soft-blocked adapter, so the unblock has to finish first.
    thread::spawn(|| {
        read("rfkill", &["unblock", "bluetooth"]);
        fire(&["bluetoothctl", "power", "on"]);
    });
}

pub fn read_power_profile() -> String {
    let current = read("powerprofilesctl", &["get"]);
    let current = current.trim();
    if current.is_empty() { PROFILE_CYCLE[0].to_owned() } else { current.to_owned() }
}

pub fn read_available_profiles() -> Vec<&'static str> {
    let listing = read("powerprofilesctl", &["list"]);
    let listed: Vec<&str> = listing
        .lines()
        .filter(|line| line.trim_end().ends_with(':'))
        .map(|line| line.trim().trim_start_matches('*').trim().trim_end_matches(':'))
        .collect();
    let available: Vec<&'static str> =
        PROFILE_CYCLE.into_iter().filter(|name| listed.contains(name)).collect();
    if available.is_empty() { vec![PROFILE_CYCLE[0]] } else { available }
}

pub fn next_power_profile(current: &str, available: &[&'static str]) -> &'static str {
    match available.iter().position(|name| *name == current) {
        Some(index) => available[(index + 1) % available.len()],
        None => available[0],
    }
}

pub fn set_power_profile(profile: &str) {
    fire(&["powerprofilesctl", "set", profile]);
}

pub fn read_battery() -> Option<Battery> {
    let report = read("upower", &["-i", UPOWER_DISPLAY_DEVICE]);
    let field = |key: &str| {
        report
            .lines()
            .filter_map(|line| line.split_once(':'))
            .find(|(name, _)| name.trim() == key)
            .map(|(_, value)| value.trim().to_owned())
    };
    let percent = field("percentage")?.trim_end_matches('%').parse().ok()?;
    let charging = matches!(field("state").as_deref(), Some("charging" | "fully-charged"));
    Some(Battery { percent, charging })
}

fn command_exists(name: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|paths| std::env::split_paths(&paths).any(|dir| dir.join(name).is_file()))
}

pub fn available_power_actions() -> Vec<PowerAction> {
    let action = |label, icon, command: &[&str], needs_confirmation| PowerAction {
        label,
        icon,
        command: command.iter().map(|part| part.to_string()).collect(),
        needs_confirmation,
    };
    let mut actions = vec![
        action("Suspend", "weather-clear-night-symbolic", &["systemctl", "suspend"], true),
        action("Log Out", "system-log-out-symbolic", &["labwc", "--exit"], true),
        action("Restart", "system-reboot-symbolic", &["systemctl", "reboot"], true),
        action("Power Off", "system-shutdown-symbolic", &["systemctl", "poweroff"], true),
    ];
    if let Some(locker) = SCREEN_LOCKERS.into_iter().map(sibling_binary).find(|program| command_exists(program)) {
        actions.insert(0, action("Lock", "system-lock-screen-symbolic", &[&locker], false));
    }
    actions
}

/// Launches the settings window (Wi-Fi, Bluetooth).
pub fn open_settings() {
    fire(&[&sibling_binary(SETTINGS_PROGRAM)]);
}

/// Path of a binary installed next to the running executable, else the bare name (PATH lookup).
/// Session autostart often lacks `~/.local/bin` in PATH.
fn sibling_binary(name: &str) -> String {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join(name)))
        .filter(|path| path.is_file())
        .map_or_else(|| name.to_owned(), |path| path.to_string_lossy().into_owned())
}

pub fn run_power_action(action: &PowerAction) {
    let command: Vec<&str> = action.command.iter().map(String::as_str).collect();
    fire(&command);
}

/// Reads all system state concurrently; each reader blocks on a subprocess.
pub fn read_snapshot() -> Snapshot {
    thread::scope(|scope| {
        let volume = scope.spawn(read_volume);
        let sinks = scope.spawn(read_sinks);
        let wifi = scope.spawn(read_wifi);
        let bluetooth = scope.spawn(read_bluetooth);
        let profile = scope.spawn(read_power_profile);
        let profiles = scope.spawn(read_available_profiles);
        let battery = scope.spawn(read_battery);
        Snapshot {
            volume: volume.join().unwrap_or_default(),
            sinks: sinks.join().unwrap_or_default(),
            wifi: wifi.join().unwrap_or_default(),
            bluetooth: bluetooth.join().unwrap_or_default(),
            profile: profile.join().unwrap_or_else(|_| PROFILE_CYCLE[0].to_owned()),
            profiles: profiles.join().unwrap_or_else(|_| vec![PROFILE_CYCLE[0]]),
            battery: battery.join().unwrap_or(None),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const STATUS: &str = "Audio\n ├─ Devices:\n │      43. Built-in Audio  [alsa]\n │  \n ├─ Sinks:\n │      52. Built-in Audio Analog Stereo        [vol: 0.40]\n │  *   65. TG-116C                             [vol: 0.67]\n │  \n ├─ Sources:\n │      53. Mic  [vol: 1.00]\n";

    #[test]
    fn parses_sinks_with_default_marker() {
        let sinks = parse_sinks(STATUS);
        assert_eq!(sinks.len(), 2);
        assert_eq!(sinks[0].name, "Built-in Audio Analog Stereo");
        assert!(!sinks[0].is_default);
        assert_eq!((sinks[1].id, sinks[1].name.as_str(), sinks[1].is_default), (65, "TG-116C", true));
    }

    #[test]
    fn next_sink_wraps_and_needs_two() {
        let sinks = parse_sinks(STATUS);
        assert_eq!(next_sink(&sinks).map(|s| s.id), Some(52));
        assert!(next_sink(&sinks[..1]).is_none());
    }
}
