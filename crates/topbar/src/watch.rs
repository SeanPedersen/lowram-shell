//! Reactive file watching: an inotify descriptor the event loop polls, so nothing wakes the process
//! until the watched file is written.

use nix::sys::inotify::{AddWatchFlags, InitFlags, Inotify};
use std::path::Path;

/// Creates the file when missing and watches it for completed writes.
pub fn watch_writes(path: &Path) -> Option<Inotify> {
    if !path.exists() {
        std::fs::create_dir_all(path.parent()?).ok()?;
        std::fs::write(path, "").ok()?;
    }
    add_watch(path, AddWatchFlags::IN_CLOSE_WRITE)
}

/// Creates the directory when missing and watches it for file writes, renames and removals.
/// Watching the directory stays valid across atomic save-and-rename updates.
pub fn watch_dir_writes(dir: &Path) -> Option<Inotify> {
    std::fs::create_dir_all(dir).ok()?;
    add_watch(dir, AddWatchFlags::IN_CLOSE_WRITE | AddWatchFlags::IN_MOVED_TO | AddWatchFlags::IN_DELETE)
}

fn add_watch(path: &Path, mask: AddWatchFlags) -> Option<Inotify> {
    let inotify = Inotify::init(InitFlags::IN_NONBLOCK | InitFlags::IN_CLOEXEC).ok()?;
    inotify.add_watch(path, mask).ok()?;
    Some(inotify)
}

/// Discards pending events; the watch only signals "something was written".
pub fn drain(inotify: &Inotify) {
    while inotify.read_events().is_ok_and(|events| !events.is_empty()) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_writes_until_drained() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/watch-test");
        let inotify = watch_dir_writes(&dir).unwrap();
        assert!(inotify.read_events().is_err(), "a fresh watch has nothing pending");

        std::fs::write(dir.join("written"), "x").unwrap();
        assert!(!inotify.read_events().unwrap().is_empty());

        std::fs::write(dir.join("written"), "y").unwrap();
        drain(&inotify);
        assert!(inotify.read_events().is_err());
    }
}
