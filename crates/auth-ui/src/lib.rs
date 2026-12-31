//! Everything the lock screen and the greeter share: a GNOME-style login UI shown on
//! `ext-session-lock` surfaces. A binary only supplies a [`Controller`] that checks the password.
//!
//! `state` (pure model and input handling) -> `ui` (pure layout, paint, hit-test) -> `shell` (Wayland).

#![forbid(unsafe_code)]

mod backdrop;
mod dump;
mod secret;
mod shell;
mod state;
mod theme;
mod ui;

pub use backdrop::Backdrop;
pub use dump::dump_png;
pub use secret::Secret;
pub use shell::{Options, ReplySender, run};
pub use state::{Kind, Model, PowerAction, Reply, Screen, User};

/// The part that differs between unlocking a session and logging in.
pub trait Controller: 'static {
    /// Checks `secret` without blocking the UI and answers through `reply`.
    fn submit(&mut self, model: &Model, secret: Secret, reply: ReplySender);

    /// The user left the prompt; abandon any half-finished authentication.
    fn cancel(&mut self) {}

    /// The compositor confirmed that nothing but our surfaces is visible.
    fn locked(&mut self) {}
}
