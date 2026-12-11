//! logind triggers: lock before suspend (holding a `delay` inhibitor until the screen is covered)
//! and on `loginctl lock-session`.

use super::lock_and_wait;
use futures_util::stream::{self, StreamExt};
use zbus::{Connection, OwnedFd, OwnedObjectPath, proxy};

#[proxy(interface = "org.freedesktop.login1.Manager", default_service = "org.freedesktop.login1", default_path = "/org/freedesktop/login1")]
trait LoginManager {
    fn inhibit(&self, what: &str, who: &str, why: &str, mode: &str) -> zbus::Result<OwnedFd>;
    fn get_session(&self, id: &str) -> zbus::Result<OwnedObjectPath>;

    #[zbus(signal)]
    fn prepare_for_sleep(&self, starting: bool) -> zbus::Result<()>;
}

#[proxy(interface = "org.freedesktop.login1.Session", default_service = "org.freedesktop.login1")]
trait LoginSession {
    #[zbus(signal)]
    fn lock(&self) -> zbus::Result<()>;
}

enum Trigger {
    Sleep { starting: bool },
    LockRequest,
}

async fn sleep_inhibitor(login: &LoginManagerProxy<'_>) -> Option<OwnedFd> {
    login
        .inhibit("sleep", "lowram-shell", "Lock the screen before suspend", "delay")
        .await
        .inspect_err(|error| eprintln!("lowram-lock: sleep inhibitor failed: {error}"))
        .ok()
}

async fn run(on_suspend: bool) -> zbus::Result<()> {
    let connection = Connection::system().await?;
    let login = LoginManagerProxy::new(&connection).await?;
    // "auto" resolves to the caller's session when the environment carries no id.
    let id = std::env::var("XDG_SESSION_ID").unwrap_or_else(|_| "auto".to_owned());
    let session = LoginSessionProxy::builder(&connection).path(login.get_session(&id).await?).build().await?;

    let sleeps = login.receive_prepare_for_sleep().await?.filter_map(|signal| async move {
        let starting = *signal.args().ok()?.starting();
        Some(Trigger::Sleep { starting })
    });
    let requests = session.receive_lock().await?.map(|_| Trigger::LockRequest);
    let mut triggers = stream::select(sleeps.boxed(), requests.boxed());

    let mut inhibitor = if on_suspend { sleep_inhibitor(&login).await } else { None };
    while let Some(trigger) = triggers.next().await {
        match trigger {
            Trigger::LockRequest => lock_and_wait(&[]),
            Trigger::Sleep { starting: true } if on_suspend => {
                lock_and_wait(&[]);
                inhibitor = None;
            }
            Trigger::Sleep { starting: false } if on_suspend => inhibitor = sleep_inhibitor(&login).await,
            Trigger::Sleep { .. } => {}
        }
    }
    drop(inhibitor);
    Ok(())
}

pub fn watch(on_suspend: bool) -> zbus::Result<()> {
    zbus::block_on(run(on_suspend))
}
