//! Pure screen model of the login UI: which screen is up, what was typed, and which
//! [`Command`] a key press or click asks the Wayland side to carry out.

use crate::secret::Secret;
use std::path::PathBuf;

const DENIED_FALLBACK: &str = "Sorry, that didn’t work. Please try again.";
const PASSWORD_PROMPT: &str = "Password";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Lock,
    Greeter,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    /// Lock screen cover: big clock, no input field yet.
    Shield,
    UserList,
    /// "Not listed?": typing a user name.
    OtherUser,
    Prompt,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Menu {
    Power,
    Session,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerAction {
    Suspend,
    Restart,
    PowerOff,
}

impl PowerAction {
    pub const ALL: [Self; 3] = [Self::Suspend, Self::Restart, Self::PowerOff];

    pub fn label(self) -> &'static str {
        match self {
            Self::Suspend => "Suspend",
            Self::Restart => "Restart",
            Self::PowerOff => "Power Off",
        }
    }

    pub fn systemctl_verb(self) -> &'static str {
        match self {
            Self::Suspend => "suspend",
            Self::Restart => "reboot",
            Self::PowerOff => "poweroff",
        }
    }

    /// Actions that end running programs need a second click.
    fn needs_confirmation(self) -> bool {
        self != Self::Suspend
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct User {
    pub name: String,
    pub display_name: String,
    pub avatar: Option<PathBuf>,
}

/// Outcome of a password check.
#[derive(Debug)]
pub enum Reply {
    Granted,
    /// Empty message = generic "didn't work" text.
    Denied(String),
    /// The authentication stack wants another answer (one-time code, new password, ...).
    Ask { prompt: String, visible: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key<'a> {
    Text(&'a str),
    Backspace,
    ClearField,
    Enter,
    Escape,
    /// Arrow up / down: moves within a list or menu.
    Previous,
    Next,
    /// Tab / Shift+Tab: moves through every control.
    Tab,
    BackTab,
}

/// Clickable regions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    User(usize),
    NotListed,
    Back,
    Reveal,
    Submit,
    PowerButton,
    Power(PowerAction),
    SessionButton,
    Session(usize),
}

/// Work the model cannot do itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Submit,
    Cancel,
    Power(PowerAction),
}

pub struct Model {
    pub kind: Kind,
    pub screen: Screen,
    pub users: Vec<User>,
    pub user: usize,
    pub typed_name: String,
    /// The prompt belongs to `typed_name` instead of `users[user]`.
    pub other_user: bool,
    pub secret: Secret,
    pub prompt: String,
    pub reveal: bool,
    pub message: Option<String>,
    pub busy: bool,
    pub caps_lock: bool,
    pub sessions: Vec<String>,
    pub session: usize,
    /// Remembered session per user (indices into `sessions`), parallel to `users`.
    pub preferred_sessions: Vec<usize>,
    pub menu: Option<Menu>,
    pub confirming: Option<PowerAction>,
    pub hover: Option<Hit>,
    /// Control holding keyboard focus; `None` is the text field.
    pub focus: Option<Hit>,
    pub battery_percent: Option<u8>,
}

impl Model {
    pub fn new(kind: Kind, users: Vec<User>) -> Self {
        let screen = match kind {
            Kind::Lock => Screen::Shield,
            Kind::Greeter => Screen::UserList,
        };
        let mut model = Self {
            kind,
            screen,
            users,
            user: 0,
            typed_name: String::new(),
            other_user: false,
            secret: Secret::default(),
            prompt: PASSWORD_PROMPT.to_owned(),
            reveal: false,
            message: None,
            busy: false,
            caps_lock: false,
            sessions: Vec::new(),
            session: 0,
            preferred_sessions: Vec::new(),
            menu: None,
            confirming: None,
            hover: None,
            focus: None,
            battery_percent: None,
        };
        model.focus = model.default_focus();
        model
    }

    pub fn has_session_picker(&self) -> bool {
        self.screen == Screen::Prompt && self.kind == Kind::Greeter && self.sessions.len() > 1
    }

    /// Preselects an account on the user list (and its session for users typed under "Not listed?").
    pub fn focus_user(&mut self, user: usize) {
        self.user = user;
        self.session = self.preferred_sessions.get(user).copied().unwrap_or(0);
        self.focus = self.default_focus();
    }

    fn default_focus(&self) -> Option<Hit> {
        match self.screen {
            Screen::UserList if self.user < self.users.len() => Some(Hit::User(self.user)),
            Screen::UserList => Some(Hit::NotListed),
            _ => None,
        }
    }

    pub fn username(&self) -> &str {
        if self.other_user {
            return &self.typed_name;
        }
        self.users.get(self.user).map_or("", |user| user.name.as_str())
    }

    pub fn key(&mut self, key: Key) -> Option<Command> {
        if self.menu.is_some() {
            return self.menu_key(key);
        }
        if self.screen == Screen::Shield {
            self.screen = Screen::Prompt;
            // Like GNOME, the first typed character is already part of the password.
            if let Key::Text(text) = key {
                self.secret.push(text);
            }
            return None;
        }
        match key {
            Key::Tab => self.move_focus(&self.controls(), true),
            Key::BackTab => self.move_focus(&self.controls(), false),
            Key::Next if self.screen == Screen::UserList => self.move_focus(&self.account_rows(), true),
            Key::Previous if self.screen == Screen::UserList => self.move_focus(&self.account_rows(), false),
            Key::Enter | Key::Text(" ") if self.focus.is_some() => return self.activate_focused(),
            _ if self.busy => {}
            _ => {
                // Typing always goes back to the text field.
                self.focus = self.default_focus();
                return match self.screen {
                    Screen::OtherUser => self.other_user_key(key),
                    Screen::Prompt => self.prompt_key(key),
                    Screen::Shield | Screen::UserList => None,
                };
            }
        }
        None
    }

    fn menu_key(&mut self, key: Key) -> Option<Command> {
        match key {
            Key::Escape => self.close_menu(),
            Key::Next | Key::Tab => self.move_focus(&self.menu_rows(), true),
            Key::Previous | Key::BackTab => self.move_focus(&self.menu_rows(), false),
            Key::Enter | Key::Text(" ") => return self.activate_focused(),
            _ => {}
        }
        None
    }

    fn account_rows(&self) -> Vec<Option<Hit>> {
        let users = (0..self.users.len()).map(|index| Some(Hit::User(index)));
        users.chain([Some(Hit::NotListed)]).collect()
    }

    /// Tab order of the current screen.
    fn controls(&self) -> Vec<Option<Hit>> {
        let power = Some(Hit::PowerButton);
        match self.screen {
            Screen::Shield => vec![None],
            Screen::UserList => self.account_rows().into_iter().chain([power]).collect(),
            Screen::OtherUser => vec![None, Some(Hit::Back), power],
            Screen::Prompt => {
                let session = self.has_session_picker().then_some(Some(Hit::SessionButton));
                [None, Some(Hit::Reveal)].into_iter().chain(session).chain([power, Some(Hit::Back)]).collect()
            }
        }
    }

    fn menu_rows(&self) -> Vec<Option<Hit>> {
        match self.menu {
            Some(Menu::Power) => PowerAction::ALL.map(|action| Some(Hit::Power(action))).to_vec(),
            Some(Menu::Session) => (0..self.sessions.len()).map(|index| Some(Hit::Session(index))).collect(),
            None => Vec::new(),
        }
    }

    fn move_focus(&mut self, ring: &[Option<Hit>], forward: bool) {
        let length = ring.len();
        if length == 0 {
            return;
        }
        let step = if forward { 1 } else { length - 1 };
        let next = match ring.iter().position(|hit| *hit == self.focus) {
            Some(current) => (current + step) % length,
            None if forward => 0,
            None => length - 1,
        };
        self.focus = ring[next];
        self.confirming = None;
        if let Some(Hit::User(index)) = self.focus {
            self.user = index;
        }
    }

    /// Enter or Space on the focused control; a menu opened this way takes the focus.
    fn activate_focused(&mut self) -> Option<Command> {
        let hit = self.focus?;
        let command = self.activate(Some(hit));
        match (hit, self.menu) {
            (Hit::PowerButton, Some(_)) => self.focus = Some(Hit::Power(PowerAction::ALL[0])),
            (Hit::SessionButton, Some(_)) => self.focus = Some(Hit::Session(self.session)),
            _ => {}
        }
        command
    }

    fn other_user_key(&mut self, key: Key) -> Option<Command> {
        match key {
            Key::Text(text) => self.typed_name.extend(text.chars().filter(|ch| !ch.is_control() && !ch.is_whitespace())),
            Key::Backspace => {
                self.typed_name.pop();
            }
            Key::ClearField => self.typed_name.clear(),
            Key::Enter if !self.typed_name.is_empty() => {
                self.screen = Screen::Prompt;
                self.message = None;
            }
            Key::Escape => return Some(self.leave_prompt()),
            _ => {}
        }
        None
    }

    fn prompt_key(&mut self, key: Key) -> Option<Command> {
        match key {
            Key::Text(text) => self.secret.push(text),
            Key::Backspace => self.secret.pop(),
            Key::ClearField => self.secret.clear(),
            Key::Enter => return self.submit(),
            Key::Escape => return Some(self.leave_prompt()),
            Key::Previous | Key::Next | Key::Tab | Key::BackTab => {}
        }
        None
    }

    fn submit(&mut self) -> Option<Command> {
        if self.secret.is_empty() {
            return None;
        }
        self.busy = true;
        self.message = None;
        self.menu = None;
        Some(Command::Submit)
    }

    fn open_prompt(&mut self, user: usize) {
        self.user = user;
        self.other_user = false;
        self.session = self.preferred_sessions.get(user).copied().unwrap_or(self.session);
        self.screen = Screen::Prompt;
        self.focus = None;
        self.message = None;
    }

    fn open_other_user(&mut self) {
        self.other_user = true;
        self.typed_name.clear();
        self.screen = Screen::OtherUser;
        self.focus = None;
        self.message = None;
    }

    fn leave_prompt(&mut self) -> Command {
        self.secret.clear();
        self.prompt = PASSWORD_PROMPT.to_owned();
        self.reveal = false;
        self.message = None;
        self.other_user = false;
        self.screen = match self.kind {
            Kind::Lock => Screen::Shield,
            Kind::Greeter => Screen::UserList,
        };
        self.focus = self.default_focus();
        Command::Cancel
    }

    fn close_menu(&mut self) {
        self.menu = None;
        self.confirming = None;
        if matches!(self.focus, Some(Hit::Power(_) | Hit::Session(_))) {
            self.focus = self.default_focus();
        }
    }

    fn toggle_menu(&mut self, menu: Menu) {
        let open = self.menu != Some(menu);
        self.close_menu();
        self.menu = open.then_some(menu);
    }

    /// A click on `hit`, or on empty space when `None`.
    pub fn click(&mut self, hit: Option<Hit>) -> Option<Command> {
        self.focus = self.default_focus();
        self.activate(hit)
    }

    fn activate(&mut self, hit: Option<Hit>) -> Option<Command> {
        match hit {
            Some(Hit::PowerButton) => self.toggle_menu(Menu::Power),
            Some(Hit::SessionButton) => self.toggle_menu(Menu::Session),
            Some(Hit::Session(index)) => {
                self.session = index;
                self.close_menu();
            }
            Some(Hit::Power(action)) => {
                if action.needs_confirmation() && self.confirming != Some(action) {
                    self.confirming = Some(action);
                    return None;
                }
                self.close_menu();
                return Some(Command::Power(action));
            }
            _ if self.menu.is_some() => self.close_menu(),
            _ if self.busy => {}
            _ if self.screen == Screen::Shield => self.screen = Screen::Prompt,
            Some(Hit::User(index)) => self.open_prompt(index),
            Some(Hit::NotListed) => self.open_other_user(),
            Some(Hit::Back) => return Some(self.leave_prompt()),
            Some(Hit::Reveal) => self.reveal = !self.reveal,
            Some(Hit::Submit) if self.screen == Screen::OtherUser => return self.other_user_key(Key::Enter),
            Some(Hit::Submit) => return self.submit(),
            None => {}
        }
        None
    }

    /// Applies the result of a check; `true` means the caller may let the user in.
    pub fn apply(&mut self, reply: Reply) -> bool {
        self.busy = false;
        self.secret.clear();
        match reply {
            Reply::Granted => return true,
            Reply::Denied(message) => {
                self.prompt = PASSWORD_PROMPT.to_owned();
                self.reveal = false;
                self.message = Some(if message.is_empty() { DENIED_FALLBACK.to_owned() } else { message });
            }
            Reply::Ask { prompt, visible } => {
                self.prompt = prompt.trim_end_matches([':', ' ']).to_owned();
                self.reveal = visible;
            }
        }
        false
    }

    /// Falls back to the cover screen after inactivity, dropping anything typed.
    pub fn rest(&mut self) -> Option<Command> {
        self.close_menu();
        let resting = matches!(self.screen, Screen::Shield | Screen::UserList);
        (!resting && !self.busy).then(|| self.leave_prompt())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn user(name: &str) -> User {
        User { name: name.to_owned(), display_name: name.to_owned(), avatar: None }
    }

    #[test]
    fn shield_keeps_the_first_character_and_submits() {
        let mut model = Model::new(Kind::Lock, vec![user("ada")]);
        model.key(Key::Text("h"));
        model.key(Key::Text("i"));
        assert_eq!((model.screen, model.secret.as_str()), (Screen::Prompt, "hi"));
        assert_eq!(model.key(Key::Enter), Some(Command::Submit));
        assert_eq!(model.key(Key::Text("x")), None);
        assert!(!model.apply(Reply::Denied(String::new())));
        assert!(model.secret.is_empty() && model.message.is_some() && !model.busy);
    }

    #[test]
    fn greeter_walks_list_other_user_and_back() {
        let mut model = Model::new(Kind::Greeter, vec![user("ada")]);
        model.key(Key::Next);
        model.key(Key::Enter);
        assert_eq!(model.screen, Screen::OtherUser);
        model.key(Key::Text("bob"));
        model.key(Key::Enter);
        assert_eq!((model.screen, model.username()), (Screen::Prompt, "bob"));
        assert_eq!(model.key(Key::Escape), Some(Command::Cancel));
        assert_eq!(model.screen, Screen::UserList);
    }

    #[test]
    fn power_off_needs_a_second_click_but_suspend_does_not() {
        let mut model = Model::new(Kind::Greeter, vec![user("ada")]);
        model.click(Some(Hit::PowerButton));
        assert_eq!(model.click(Some(Hit::Power(PowerAction::PowerOff))), None);
        assert_eq!(model.click(Some(Hit::Power(PowerAction::PowerOff))), Some(Command::Power(PowerAction::PowerOff)));
        model.click(Some(Hit::PowerButton));
        assert_eq!(model.click(Some(Hit::Power(PowerAction::Suspend))), Some(Command::Power(PowerAction::Suspend)));
    }

    #[test]
    fn keyboard_picks_a_session_and_returns_to_the_password() {
        let mut model = Model::new(Kind::Greeter, vec![user("ada")]);
        model.sessions = vec!["one".into(), "two".into()];
        model.key(Key::Enter);
        model.key(Key::Tab);
        model.key(Key::Tab);
        assert_eq!(model.focus, Some(Hit::SessionButton));
        model.key(Key::Enter);
        model.key(Key::Next);
        model.key(Key::Enter);
        assert_eq!((model.session, model.menu, model.focus), (1, None, None));
        model.key(Key::Text("pw"));
        assert_eq!(model.key(Key::Enter), Some(Command::Submit));
    }

    #[test]
    fn keyboard_reaches_the_power_menu_and_confirms() {
        let mut model = Model::new(Kind::Greeter, vec![user("ada")]);
        model.key(Key::BackTab);
        assert_eq!(model.focus, Some(Hit::PowerButton));
        model.key(Key::Text(" "));
        model.key(Key::Previous);
        assert_eq!(model.key(Key::Enter), None);
        assert_eq!(model.key(Key::Enter), Some(Command::Power(PowerAction::PowerOff)));
        assert_eq!(model.focus, Some(Hit::User(0)));
    }

    #[test]
    fn typing_leaves_a_focused_button_and_escape_closes_menus_first() {
        let mut model = Model::new(Kind::Lock, vec![user("ada")]);
        model.key(Key::Text("a"));
        model.key(Key::Tab);
        model.key(Key::Text("b"));
        assert_eq!((model.focus, model.secret.as_str()), (None, "ab"));
        model.key(Key::BackTab);
        model.key(Key::BackTab);
        assert_eq!(model.focus, Some(Hit::PowerButton));
        model.key(Key::Enter);
        model.key(Key::Escape);
        assert_eq!((model.menu, model.screen), (None, Screen::Prompt));
    }

    #[test]
    fn selecting_a_user_restores_their_session() {
        let mut model = Model::new(Kind::Greeter, vec![user("ada"), user("bob")]);
        model.sessions = vec!["labwc".into(), "GNOME".into()];
        model.preferred_sessions = vec![0, 1];
        model.click(Some(Hit::User(1)));
        assert_eq!(model.session, 1);
    }
}
