//! Pure dialog state: typed input, focus and the course of one authentication.

use auth_ui::Secret;

pub const DEFAULT_PROMPT: &str = "Password";
const DENIED_MESSAGE: &str = "That didn't work. Please try again.";
const CAPS_LOCK_MESSAGE: &str = "Caps Lock is on";
const CHECKING_MESSAGE: &str = "Checking…";
const FOCUS_ORDER: [Control; 4] = [Control::Field, Control::Reveal, Control::Cancel, Control::Authenticate];

/// What polkitd asks the user to authorize.
#[derive(Clone, Debug, Default)]
pub struct Request {
    pub cookie: String,
    pub message: String,
    pub user: String,
    pub is_own_account: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Control {
    Field,
    Reveal,
    Cancel,
    Authenticate,
}

pub enum Key<'a> {
    Text(&'a str),
    Backspace,
    ClearField,
    Enter,
    Escape,
    Tab,
    BackTab,
}

pub enum Command {
    Submit(Secret),
    Cancel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tone {
    Dim,
    Warning,
    Error,
}

pub struct Model {
    pub request: Request,
    pub secret: Secret,
    pub prompt: String,
    pub reveal: bool,
    pub focus: Control,
    pub hover: Option<Control>,
    pub caps_lock: bool,
    pub checking: bool,
    /// Last PAM message of the running attempt, e.g. why the account is locked.
    pam_message: Option<String>,
    error: Option<String>,
}

impl Model {
    pub fn new(request: Request, caps_lock: bool) -> Self {
        let prompt = initial_prompt(&request);
        Self {
            request,
            secret: Secret::default(),
            prompt,
            reveal: false,
            focus: Control::Field,
            hover: None,
            caps_lock,
            checking: false,
            pam_message: None,
            error: None,
        }
    }

    pub fn can_submit(&self) -> bool {
        !self.checking && !self.secret.is_empty()
    }

    /// The line below the field.
    pub fn notice(&self) -> Option<(&str, Tone)> {
        if self.checking {
            return Some((self.pam_message.as_deref().unwrap_or(CHECKING_MESSAGE), Tone::Dim));
        }
        if let Some(error) = &self.error {
            return Some((error, Tone::Error));
        }
        if self.caps_lock {
            return Some((CAPS_LOCK_MESSAGE, Tone::Warning));
        }
        self.pam_message.as_deref().map(|message| (message, Tone::Dim))
    }

    pub fn key(&mut self, key: Key) -> Option<Command> {
        match key {
            Key::Escape => return Some(Command::Cancel),
            Key::Tab => self.move_focus(1),
            Key::BackTab => self.move_focus(FOCUS_ORDER.len() - 1),
            Key::Enter if self.focus == Control::Field => return self.submit(),
            Key::Enter => return self.activate(self.focus),
            Key::Text(" ") if self.focus != Control::Field => return self.activate(self.focus),
            _ if self.checking => {}
            Key::Text(text) => self.edit(|secret| secret.push(text)),
            Key::Backspace => self.edit(Secret::pop),
            Key::ClearField => self.edit(Secret::clear),
        }
        None
    }

    pub fn activate(&mut self, control: Control) -> Option<Command> {
        match control {
            Control::Field => self.focus = Control::Field,
            Control::Reveal => self.reveal = !self.reveal,
            Control::Cancel => return Some(Command::Cancel),
            Control::Authenticate => return self.submit(),
        }
        None
    }

    /// PAM asks a follow-up question.
    pub fn ask(&mut self, label: String, echo: bool) {
        self.checking = false;
        self.prompt = if label.is_empty() { DEFAULT_PROMPT.to_owned() } else { label };
        self.reveal = echo;
        self.focus = Control::Field;
    }

    pub fn show_message(&mut self, message: String) {
        self.pam_message = Some(message).filter(|message| !message.is_empty());
    }

    /// The attempt ended without success; the next one starts from an empty field.
    pub fn fail(&mut self, reason: Option<String>) {
        self.error = reason.or_else(|| self.pam_message.take()).or_else(|| Some(DENIED_MESSAGE.to_owned()));
        self.pam_message = None;
        self.checking = false;
        self.reveal = false;
        self.secret.clear();
        self.prompt = initial_prompt(&self.request);
        self.focus = Control::Field;
    }

    fn edit(&mut self, change: impl FnOnce(&mut Secret)) {
        self.focus = Control::Field;
        self.error = None;
        change(&mut self.secret);
    }

    /// An empty password never reaches PAM: a stray Enter must not count as a failed login.
    fn submit(&mut self) -> Option<Command> {
        if !self.can_submit() {
            return None;
        }
        self.checking = true;
        self.reveal = false;
        self.error = None;
        self.pam_message = None;
        Some(Command::Submit(std::mem::take(&mut self.secret)))
    }

    fn move_focus(&mut self, steps: usize) {
        let current = FOCUS_ORDER.iter().position(|control| *control == self.focus).unwrap_or(0);
        self.focus = FOCUS_ORDER[(current + steps) % FOCUS_ORDER.len()];
    }
}

fn initial_prompt(request: &Request) -> String {
    match request.is_own_account {
        true => DEFAULT_PROMPT.to_owned(),
        false => format!("{DEFAULT_PROMPT} for {}", request.user),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model() -> Model {
        Model::new(Request { user: "root".to_owned(), ..Request::default() }, false)
    }

    #[test]
    fn submits_typed_password_once() {
        let mut model = model();
        assert!(model.key(Key::Enter).is_none());
        model.key(Key::Text("pw"));
        let Some(Command::Submit(secret)) = model.key(Key::Enter) else { panic!("no submit") };
        assert_eq!(secret.as_str(), "pw");
        assert!(model.checking && model.secret.is_empty());
        model.key(Key::Text("x"));
        assert!(model.key(Key::Enter).is_none() && model.secret.is_empty());
        assert!(matches!(model.key(Key::Escape), Some(Command::Cancel)));
    }

    #[test]
    fn failure_shows_the_pam_reason_until_typing_resumes() {
        let mut model = model();
        model.key(Key::Text("pw"));
        model.key(Key::Enter);
        model.show_message("Account locked".to_owned());
        model.fail(None);
        assert_eq!(model.notice(), Some(("Account locked", Tone::Error)));
        model.key(Key::Text("p"));
        assert_eq!(model.notice(), None);
        model.fail(None);
        assert_eq!(model.notice(), Some((DENIED_MESSAGE, Tone::Error)));
    }

    #[test]
    fn follow_up_prompt_replaces_the_label_until_the_next_attempt() {
        let mut model = model();
        assert_eq!(model.prompt, "Password for root");
        model.ask("Code".to_owned(), true);
        assert!(model.reveal && model.prompt == "Code");
        model.fail(None);
        assert!(!model.reveal && model.prompt == "Password for root");
    }

    #[test]
    fn tab_reaches_every_control_and_space_activates() {
        let mut model = model();
        model.key(Key::BackTab);
        assert_eq!(model.focus, Control::Authenticate);
        model.key(Key::Tab);
        model.key(Key::Tab);
        model.key(Key::Text(" "));
        assert!(model.reveal && model.secret.is_empty());
        model.key(Key::Tab);
        assert!(matches!(model.key(Key::Text(" ")), Some(Command::Cancel)));
    }
}
