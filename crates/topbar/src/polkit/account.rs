//! Local accounts: whose password the dialog asks for.

use nix::unistd::{Uid, User};

pub fn current_uid() -> u32 {
    Uid::current().as_raw()
}

pub fn user_name(uid: u32) -> Option<String> {
    User::from_uid(Uid::from_raw(uid)).ok().flatten().map(|user| user.name)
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
