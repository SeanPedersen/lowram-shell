//! The user who runs the locker, from the password database.

use auth_ui::User;
use std::ffi::CStr;
use std::path::PathBuf;

const AVATAR_DIR: &str = "/var/lib/AccountsService/icons";

pub fn current_user() -> Option<User> {
    // SAFETY: `getpwuid` returns a pointer into static storage that is read at once, before
    // any other thread exists.
    let (name, gecos) = unsafe {
        let entry = libc::getpwuid(libc::getuid()).as_ref()?;
        let read = |field: *const libc::c_char| (!field.is_null()).then(|| CStr::from_ptr(field).to_string_lossy().into_owned());
        (read(entry.pw_name)?, read(entry.pw_gecos).unwrap_or_default())
    };
    let full_name = gecos.split(',').next().unwrap_or_default();
    let display_name = if full_name.is_empty() { name.clone() } else { full_name.to_owned() };
    let avatar = Some(PathBuf::from(AVATAR_DIR).join(&name)).filter(|path| path.is_file());
    Some(User { name, display_name, avatar })
}
