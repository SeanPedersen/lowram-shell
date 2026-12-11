//! Human accounts from `/etc/passwd` with their AccountsService pictures.

use auth_ui::User;
use std::path::PathBuf;

const PASSWD_PATH: &str = "/etc/passwd";
const AVATAR_DIR: &str = "/var/lib/AccountsService/icons";
const HUMAN_UIDS: std::ops::RangeInclusive<u32> = 1000..=59999;
const LOGIN_DISABLED_SHELLS: [&str; 2] = ["nologin", "false"];

pub struct Account {
    pub user: User,
    pub shell: String,
}

fn parse(passwd: &str) -> Vec<Account> {
    passwd
        .lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split(':').collect();
            let [name, _, uid, _, gecos, _, shell] = fields[..] else { return None };
            let human = HUMAN_UIDS.contains(&uid.parse().ok()?);
            let can_log_in = !LOGIN_DISABLED_SHELLS.contains(&shell.rsplit('/').next()?);
            (human && can_log_in).then(|| {
                let full_name = gecos.split(',').next().unwrap_or_default();
                let display_name = if full_name.is_empty() { name } else { full_name };
                let user = User { name: name.to_owned(), display_name: display_name.to_owned(), avatar: None };
                Account { user, shell: shell.to_owned() }
            })
        })
        .collect()
}

pub fn list() -> Vec<Account> {
    let mut accounts = parse(&std::fs::read_to_string(PASSWD_PATH).unwrap_or_default());
    for account in &mut accounts {
        account.user.avatar = Some(PathBuf::from(AVATAR_DIR).join(&account.user.name)).filter(|path| path.is_file());
    }
    accounts
}

/// Login shell of a listed or manually typed user.
pub fn shell_of(accounts: &[Account], username: &str) -> Option<String> {
    accounts.iter().find(|account| account.user.name == username).map(|account| account.shell.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_only_people_who_can_log_in() {
        let accounts = parse("root:x:0:0::/root:/bin/bash\nada:x:1000:1000:Ada L,,:/home/ada:/bin/zsh\nsvc:x:1001:1001::/:/usr/bin/nologin\nnobody:x:65534:65534::/:/usr/bin/nologin\n");
        assert_eq!(accounts.len(), 1);
        assert_eq!((accounts[0].user.display_name.as_str(), accounts[0].shell.as_str()), ("Ada L", "/bin/zsh"));
    }
}
