//! The custom text shown at the top left, written by the `bartext` shell function.

use std::path::PathBuf;

const FILE_NAME: &str = ".cache/bartext";
/// The shell function pads the file with this invisible character; it must not reach the screen.
const INVISIBLE_PADDING: char = '\u{2800}';

pub fn path() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(FILE_NAME))
}

pub fn read() -> String {
    let Some(contents) = path().and_then(|path| std::fs::read_to_string(path).ok()) else { return String::new() };
    let first_line = contents.lines().next().unwrap_or_default();
    first_line.trim_matches(|ch: char| ch.is_whitespace() || ch == INVISIBLE_PADDING).to_owned()
}
