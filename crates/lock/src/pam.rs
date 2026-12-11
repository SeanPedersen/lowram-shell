//! Minimal libpam binding: one password check for one user.

use auth_ui::Secret;
use std::ffi::{CString, c_char, c_int, c_void};

/// Arch's common authentication stack (password hash, faillock).
const SERVICE: &std::ffi::CStr = c"system-auth";

const PAM_SUCCESS: c_int = 0;
const PAM_BUF_ERR: c_int = 5;
const PAM_CONV_ERR: c_int = 19;
const PAM_PROMPT_ECHO_OFF: c_int = 1;

#[repr(C)]
struct Message {
    style: c_int,
    text: *const c_char,
}

#[repr(C)]
struct Response {
    text: *mut c_char,
    retcode: c_int,
}

type Converse = extern "C" fn(c_int, *mut *const Message, *mut *mut Response, *mut c_void) -> c_int;

#[repr(C)]
struct Conversation {
    converse: Converse,
    data: *mut c_void,
}

#[link(name = "pam")]
unsafe extern "C" {
    fn pam_start(service: *const c_char, user: *const c_char, conversation: *const Conversation, handle: *mut *mut c_void) -> c_int;
    fn pam_authenticate(handle: *mut c_void, flags: c_int) -> c_int;
    fn pam_end(handle: *mut c_void, status: c_int) -> c_int;
}

/// Answers every hidden prompt with the password. PAM takes ownership of the allocations.
extern "C" fn answer_with_password(count: c_int, messages: *mut *const Message, responses: *mut *mut Response, data: *mut c_void) -> c_int {
    let Ok(count) = usize::try_from(count) else { return PAM_CONV_ERR };
    // SAFETY: `data` is the `&str` passed to `pam_start`, alive until `pam_end`; `messages` holds
    // `count` pointers (Linux-PAM layout); allocations use the C allocator as PAM expects.
    unsafe {
        let password: &str = *data.cast::<&str>();
        let replies = libc::calloc(count, size_of::<Response>()).cast::<Response>();
        if replies.is_null() {
            return PAM_BUF_ERR;
        }
        for index in 0..count {
            if (**messages.add(index)).style != PAM_PROMPT_ECHO_OFF {
                continue;
            }
            let copy = libc::calloc(password.len() + 1, 1).cast::<u8>();
            if copy.is_null() {
                return PAM_BUF_ERR;
            }
            std::ptr::copy_nonoverlapping(password.as_ptr(), copy, password.len());
            (*replies.add(index)).text = copy.cast();
        }
        *responses = replies;
    }
    PAM_SUCCESS
}

/// Blocks while PAM works (including its delay after a wrong password).
pub fn authenticate(username: &str, secret: &Secret) -> Result<(), i32> {
    let username = CString::new(username).map_err(|_| PAM_CONV_ERR)?;
    // SAFETY: `pam_start` receives valid strings and a conversation that outlives the transaction.
    transaction(secret, |conversation, handle| unsafe { pam_start(SERVICE.as_ptr(), username.as_ptr(), conversation, handle) })
}

/// One authentication on the handle that `start` opens.
fn transaction(secret: &Secret, start: impl FnOnce(&Conversation, &mut *mut c_void) -> c_int) -> Result<(), i32> {
    let password: &str = secret.as_str();
    let conversation = Conversation { converse: answer_with_password, data: (&raw const password).cast_mut().cast() };
    let mut handle = std::ptr::null_mut();
    let started = start(&conversation, &mut handle);
    if started != PAM_SUCCESS {
        return Err(started);
    }
    // SAFETY: the handle is open, and the conversation data lives until after `pam_end`.
    let status = unsafe {
        let status = pam_authenticate(handle, 0);
        pam_end(handle, status);
        status
    };
    if status != PAM_SUCCESS {
        return Err(status);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[link(name = "pam")]
    unsafe extern "C" {
        fn pam_start_confdir(service: *const c_char, user: *const c_char, conversation: *const Conversation, confdir: *const c_char, handle: *mut *mut c_void) -> c_int;
    }

    /// Runs the real libpam against a private service whose only module hands the password it
    /// received to a script, so no account, root or failed-login counter is involved.
    #[test]
    fn password_reaches_pam_unchanged() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/pam-test");
        std::fs::create_dir_all(&dir).unwrap();
        let script = dir.join("expect.sh");
        std::fs::write(&script, "#!/bin/sh\ntest \"$(tr -d '\\000')\" = 'correct hörse $1'\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::write(dir.join("check"), format!("auth required pam_exec.so quiet expose_authtok {}\n", script.display())).unwrap();
        let confdir = CString::new(dir.to_str().unwrap()).unwrap();

        let attempt = |typed: &str| {
            let mut secret = Secret::default();
            secret.push(typed);
            // SAFETY: all strings are valid and outlive the transaction.
            transaction(&secret, |conversation, handle| unsafe { pam_start_confdir(c"check".as_ptr(), c"nobody".as_ptr(), conversation, confdir.as_ptr(), handle) })
        };
        assert_eq!(attempt("correct hörse $1\n"), Ok(()));
        assert!(attempt("wrong").is_err());
    }
}
