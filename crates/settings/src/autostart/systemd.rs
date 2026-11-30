//! systemd user units (services, timers, sockets) via `systemctl --user`.
//! Enable/disable changes autostart only; start/stop act on the running unit.

use crate::cmd;
use std::collections::HashMap;

const SYSTEMCTL: &str = "systemctl";
const UNIT_TYPES: &str = "--type=service,timer,socket,target";
const LISTED_SUFFIXES: [&str; 3] = [".service", ".timer", ".socket"];
const TEMPLATE_MARKER: &str = "@.";
/// Active while a session runs XDG autostart files through systemd's generator.
pub const XDG_AUTOSTART_TARGET: &str = "xdg-desktop-autostart.target";

#[derive(Clone, Debug, PartialEq)]
pub struct UnitFile {
    pub name: String,
    pub enabled: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct UnitStatus {
    pub active: String,
    pub sub: String,
    pub description: String,
}

/// Enabled or disabled (i.e. toggleable) non-template units from `list-unit-files`.
pub fn parse_unit_files(text: &str) -> Vec<UnitFile> {
    text.lines()
        .filter_map(|line| {
            let mut columns = line.split_whitespace();
            let name = columns.next()?;
            let enabled = match columns.next()? {
                "enabled" => true,
                "disabled" => false,
                _ => return None,
            };
            let listed = LISTED_SUFFIXES.iter().any(|suffix| name.ends_with(suffix)) && !name.contains(TEMPLATE_MARKER);
            listed.then(|| UnitFile { name: name.to_owned(), enabled })
        })
        .collect()
}

/// `list-units --plain` rows: UNIT LOAD ACTIVE SUB DESCRIPTION…
pub fn parse_units(text: &str) -> HashMap<String, UnitStatus> {
    text.lines()
        .filter_map(|line| {
            let mut columns = line.split_whitespace();
            let name = columns.next()?.to_owned();
            let _load = columns.next()?;
            let active = columns.next()?.to_owned();
            let sub = columns.next()?.to_owned();
            let description = columns.collect::<Vec<_>>().join(" ");
            Some((name, UnitStatus { active, sub, description }))
        })
        .collect()
}

pub fn read_unit_files() -> Vec<UnitFile> {
    parse_unit_files(&cmd::read(SYSTEMCTL, &["--user", "list-unit-files", UNIT_TYPES, "--no-legend", "--no-pager"]))
}

pub fn read_units() -> HashMap<String, UnitStatus> {
    parse_units(&cmd::read(SYSTEMCTL, &["--user", "list-units", UNIT_TYPES, "--all", "--no-legend", "--plain", "--no-pager"]))
}

fn run(verb: &str, unit: &str) -> Result<(), String> {
    let output = cmd::run(SYSTEMCTL, &["--user", verb, unit], None, cmd::QUICK_TIMEOUT);
    if output.success {
        return Ok(());
    }
    let reason = output.text.lines().find(|line| !line.trim().is_empty()).unwrap_or("timed out").trim().to_owned();
    Err(format!("systemctl {verb} {unit}: {reason}"))
}

pub fn set_enabled(unit: &str, enabled: bool) -> Result<(), String> {
    run(if enabled { "enable" } else { "disable" }, unit)
}

pub fn start(unit: &str) -> Result<(), String> {
    run("start", unit)
}

pub fn stop(unit: &str) -> Result<(), String> {
    run("stop", unit)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unit_files_keep_toggleable_units_only() {
        let text = "a.service enabled enabled\nb@.service disabled enabled\nc.socket disabled enabled\nd.service static -\ne.target enabled enabled\n";
        let names: Vec<_> = parse_unit_files(text).into_iter().map(|unit| (unit.name, unit.enabled)).collect();
        assert_eq!(names, [("a.service".to_owned(), true), ("c.socket".to_owned(), false)]);
    }

    #[test]
    fn units_keep_full_description() {
        let units = parse_units("pipewire.service loaded active running PipeWire Multimedia Service\n");
        let status = &units["pipewire.service"];
        assert_eq!((status.active.as_str(), status.sub.as_str()), ("active", "running"));
        assert_eq!(status.description, "PipeWire Multimedia Service");
    }
}
