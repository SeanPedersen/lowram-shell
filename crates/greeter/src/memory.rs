//! Remembers the last user and each user's last session across boots.

const STATE_PATH: &str = "/var/cache/lowram-greeter/state";
const LAST_USER_KEY: &str = "last-user";
const SESSION_KEY_PREFIX: &str = "session.";

#[derive(Default)]
pub struct Memory {
    entries: Vec<(String, String)>,
}

impl Memory {
    fn parse(content: &str) -> Self {
        let entries = content.lines().filter_map(|line| line.split_once('=')).map(|(k, v)| (k.to_owned(), v.to_owned()));
        Self { entries: entries.collect() }
    }

    fn get(&self, key: &str) -> Option<&str> {
        self.entries.iter().find(|(name, _)| name == key).map(|(_, value)| value.as_str())
    }

    fn set(&mut self, key: String, value: &str) {
        self.entries.retain(|(name, _)| *name != key);
        self.entries.push((key, value.to_owned()));
    }

    fn serialize(&self) -> String {
        self.entries.iter().map(|(key, value)| format!("{key}={value}\n")).collect()
    }

    pub fn load() -> Self {
        Self::parse(&std::fs::read_to_string(STATE_PATH).unwrap_or_default())
    }

    pub fn last_user(&self) -> Option<&str> {
        self.get(LAST_USER_KEY)
    }

    pub fn session_of(&self, user: &str) -> Option<&str> {
        self.get(&format!("{SESSION_KEY_PREFIX}{user}"))
    }

    /// Best effort: logging in must not fail because the cache is not writable.
    pub fn remember(user: &str, session: &str) {
        let mut memory = Self::load();
        memory.set(LAST_USER_KEY.to_owned(), user);
        memory.set(format!("{SESSION_KEY_PREFIX}{user}"), session);
        if let Err(error) = std::fs::write(STATE_PATH, memory.serialize()) {
            eprintln!("lowram-greeter: cannot save {STATE_PATH}: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replaces_entries_and_round_trips() {
        let mut memory = Memory::parse("last-user=bob\nsession.bob=gnome\n");
        memory.set(LAST_USER_KEY.to_owned(), "ada");
        let reread = Memory::parse(&memory.serialize());
        assert_eq!((reread.last_user(), reread.session_of("bob")), (Some("ada"), Some("gnome")));
    }
}
