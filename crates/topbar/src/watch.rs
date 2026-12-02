//! Reactive file watching: an inotify descriptor the event loop polls, so nothing wakes the process
//! until the watched file is written.

use std::ffi::CString;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::path::Path;

const EVENT_BUFFER_BYTES: usize = 512;

/// Creates the file when missing and watches it for completed writes.
pub fn watch_writes(path: &Path) -> Option<OwnedFd> {
    if !path.exists() {
        std::fs::create_dir_all(path.parent()?).ok()?;
        std::fs::write(path, "").ok()?;
    }
    add_watch(path, libc::IN_CLOSE_WRITE)
}

/// Creates the directory when missing and watches it for file writes, renames and removals.
/// Watching the directory stays valid across atomic save-and-rename updates.
pub fn watch_dir_writes(dir: &Path) -> Option<OwnedFd> {
    std::fs::create_dir_all(dir).ok()?;
    add_watch(dir, libc::IN_CLOSE_WRITE | libc::IN_MOVED_TO | libc::IN_DELETE)
}

fn add_watch(path: &Path, mask: u32) -> Option<OwnedFd> {
    let c_path = CString::new(path.as_os_str().as_encoded_bytes()).ok()?;
    // SAFETY: plain syscalls; the descriptor returned by `inotify_init1` is owned exactly once.
    unsafe {
        let fd = libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC);
        if fd < 0 {
            return None;
        }
        let owned = OwnedFd::from_raw_fd(fd);
        (libc::inotify_add_watch(owned.as_raw_fd(), c_path.as_ptr(), mask) >= 0).then_some(owned)
    }
}

/// Discards pending events; the watch only signals "something was written".
pub fn drain(fd: i32) {
    let mut buffer = [0u8; EVENT_BUFFER_BYTES];
    // SAFETY: reads into a local buffer of the stated length from a non-blocking descriptor.
    while unsafe { libc::read(fd, buffer.as_mut_ptr().cast(), buffer.len()) } > 0 {}
}
