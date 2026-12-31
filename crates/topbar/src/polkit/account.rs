//! Local accounts: whose password the dialog asks for.

use std::ffi::CStr;

const PASSWD_BUFFER_BYTES: usize = 16 * 1024;

pub fn current_uid() -> u32 {
    // SAFETY: getuid has no preconditions and cannot fail.
    unsafe { libc::getuid() }
}

pub fn user_name(uid: u32) -> Option<String> {
    let mut buffer = vec![0; PASSWD_BUFFER_BYTES];
    let mut entry = std::mem::MaybeUninit::<libc::passwd>::uninit();
    let mut found = std::ptr::null_mut();
    // SAFETY: all pointers are valid for the call and the buffer length is passed along.
    let status = unsafe { libc::getpwuid_r(uid, entry.as_mut_ptr(), buffer.as_mut_ptr(), buffer.len(), &mut found) };
    if status != 0 || found.is_null() {
        return None;
    }
    // SAFETY: `found` points to the filled entry, whose strings live in `buffer`.
    let name = unsafe { CStr::from_ptr((*found).pw_name) };
    name.to_str().ok().map(str::to_owned)
}

/// Like GNOME: your own account if it may authorize, else root, else the first candidate.
pub fn preferred(candidates: &[u32], own_uid: u32) -> Option<u32> {
    const ROOT_UID: u32 = 0;
    let choice = [own_uid, ROOT_UID].into_iter().find(|uid| candidates.contains(uid));
    choice.or_else(|| candidates.first().copied())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefers_own_account_then_root() {
        assert_eq!(preferred(&[0, 1001, 1000], 1000), Some(1000));
        assert_eq!(preferred(&[1001, 0], 1000), Some(0));
        assert_eq!(preferred(&[1001, 1002], 1000), Some(1001));
        assert_eq!(preferred(&[], 1000), None);
    }

    #[test]
    fn resolves_root() {
        assert_eq!(user_name(0).as_deref(), Some("root"));
    }
}
