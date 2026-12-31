//! The user who runs the locker, from the password database.

use auth_ui::User;
use nix::unistd::Uid;
use std::path::PathBuf;

const AVATAR_DIR: &str = "/var/lib/AccountsService/icons";

pub fn current_user() -> Option<User> {
    let account = nix::unistd::User::from_uid(Uid::current()).ok()??;
    let (name, gecos) = (account.name, account.gecos.to_string_lossy());
    let full_name = gecos.split(',').next().unwrap_or_default();
    let display_name = if full_name.is_empty() { name.clone() } else { full_name.to_owned() };
    let avatar = Some(PathBuf::from(AVATAR_DIR).join(&name)).filter(|path| path.is_file());
    Some(User { name, display_name, avatar })
}
