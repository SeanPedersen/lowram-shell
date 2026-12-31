//! GNOME-style login screen for greetd. It covers its own minimal compositor with the same
//! session-lock surfaces the lock screen uses; greetd does the authentication.
//!
//! Usage: `lowram-greeter` (needs `GREETD_SOCK`) or `lowram-greeter --dump <screen> <file.png>`.

#![forbid(unsafe_code)]

mod greetd;
mod memory;
mod sessions;
mod users;

use auth_ui::{Backdrop, Controller, Kind, Model, Options, Reply, ReplySender, Secret};
use greetd::{Conversation, Socket};
use memory::Memory;
use sessions::Session;
use std::process::ExitCode;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const BLANK_AFTER: Duration = Duration::from_secs(120);

struct Login {
    conversation: Arc<Mutex<Conversation<Socket>>>,
    sessions: Vec<Session>,
    accounts: Vec<users::Account>,
}

impl Controller for Login {
    fn submit(&mut self, model: &Model, secret: Secret, reply: ReplySender) {
        let username = model.username().to_owned();
        let Some(session) = self.sessions.get(model.session).cloned() else {
            let _ = reply.send(Reply::Denied("No session is installed".to_owned()));
            return;
        };
        let shell = users::shell_of(&self.accounts, &username);
        let conversation = Arc::clone(&self.conversation);
        std::thread::spawn(move || {
            let Ok(mut conversation) = conversation.lock() else { return };
            let outcome = conversation.answer(&username, &secret, &session.start_request(shell.as_deref()));
            if matches!(outcome, Reply::Granted) {
                Memory::remember(&username, &session.id);
            }
            let _ = reply.send(outcome);
        });
    }

    fn cancel(&mut self) {
        if let Ok(mut conversation) = self.conversation.lock() {
            conversation.cancel();
        }
    }
}

/// Screen model preselecting the last user and each user's last session.
fn model(accounts: &[users::Account], sessions: &[Session], memory: &Memory) -> Model {
    let mut model = Model::new(Kind::Greeter, accounts.iter().map(|account| account.user.clone()).collect());
    let index_of = |id: &str| sessions.iter().position(|session| session.id == id);
    model.sessions = sessions.iter().map(|session| session.name.clone()).collect();
    model.preferred_sessions = accounts
        .iter()
        .map(|account| memory.session_of(&account.user.name).and_then(index_of).unwrap_or(0))
        .collect();
    let last = accounts.iter().position(|account| Some(account.user.name.as_str()) == memory.last_user());
    model.focus_user(last.unwrap_or(0));
    model
}

fn login() -> Result<(), String> {
    let accounts = users::list();
    let sessions = sessions::list();
    let model = model(&accounts, &sessions, &Memory::load());
    let conversation = Arc::new(Mutex::new(Conversation::new(Socket::connect()?)));
    let options = Options { backdrop: Backdrop::greeter(), blank_after: BLANK_AFTER, start_blanked: false };
    auth_ui::run(model, options, Login { conversation, sessions, accounts })
}

fn dump(screen: &str, path: &str) -> Result<(), String> {
    let model = model(&users::list(), &sessions::list(), &Memory::load());
    auth_ui::dump_png(model, &Backdrop::greeter(), screen, path)
}

fn main() -> ExitCode {
    gfx::clock::init_locale();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let arg = |index: usize, default: &'static str| args.get(index).map(String::as_str).unwrap_or(default);
    let result = match args.first().map(String::as_str) {
        None => login(),
        Some("--dump") => dump(arg(1, "users"), arg(2, "greeter.png")),
        Some(other) => Err(format!("unknown argument {other}")),
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("lowram-greeter: {error}");
            ExitCode::FAILURE
        }
    }
}
