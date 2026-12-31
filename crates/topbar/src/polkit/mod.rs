//! The session's polkit authentication agent: registers with polkitd (again whenever it restarts)
//! and starts `lowram-polkit-dialog` for each request, so no password UI is resident.
//! One dialog at a time; the password itself never reaches this process.

mod account;
mod dialog;

use crate::launch;
use dialog::{Request, Verdict};
use futures_channel::oneshot;
use futures_util::StreamExt;
use futures_util::future::{Either, select};
use futures_util::lock::Mutex as AsyncMutex;
use std::collections::HashMap;
use std::path::PathBuf;
use std::pin::pin;
use std::sync::{Arc, Mutex};
use zbus::fdo::DBusProxy;
use zbus::{Connection, DBusError, OwnedObjectPath, OwnedVariant, Variant, interface, proxy};

const DIALOG_PROGRAM: &str = "lowram-polkit-dialog";
const AUTHORITY_NAME: &str = "org.freedesktop.PolicyKit1";
const AGENT_PATH: &str = "/org/freedesktop/PolicyKit1/AuthenticationAgent";
const FALLBACK_LOCALE: &str = "C";

/// polkit's `(sa{sv})` for subjects and identities: a kind and its properties.
type Identity = (String, HashMap<String, OwnedVariant>);

/// Open requests by cookie; dropping an entry withdraws the request.
type OpenRequests = Arc<Mutex<HashMap<String, oneshot::Sender<()>>>>;

#[derive(Debug, DBusError)]
#[zbus(prefix = "org.freedesktop.PolicyKit1.Error")]
enum AgentError {
    #[zbus(error)]
    ZBus(zbus::Error),
    Failed(String),
    Cancelled(String),
}

#[proxy(
    interface = "org.freedesktop.PolicyKit1.Authority",
    default_service = "org.freedesktop.PolicyKit1",
    default_path = "/org/freedesktop/PolicyKit1/Authority"
)]
trait Authority {
    fn register_authentication_agent(&self, subject: &(&str, HashMap<&str, Variant<'_>>), locale: &str, object_path: &str) -> zbus::Result<()>;
}

#[proxy(interface = "org.freedesktop.login1.Manager", default_service = "org.freedesktop.login1", default_path = "/org/freedesktop/login1")]
trait LoginManager {
    fn get_session(&self, id: &str) -> zbus::Result<OwnedObjectPath>;
}

#[proxy(interface = "org.freedesktop.login1.Session", default_service = "org.freedesktop.login1")]
trait LoginSession {
    #[zbus(property)]
    fn id(&self) -> zbus::Result<String>;
}

struct Agent {
    program: PathBuf,
    open: OpenRequests,
    /// Held while a dialog is on screen.
    screen: AsyncMutex<()>,
}

/// Only user accounts can be asked for a password; polkitd expands admin groups itself.
fn user_ids(identities: &[Identity]) -> Vec<u32> {
    let users = identities.iter().filter(|(kind, _)| kind == "unix-user");
    users.filter_map(|(_, properties)| u32::try_from(properties.get("uid")?).ok()).collect()
}

impl Agent {
    async fn ask(&self, request: &Request) -> Result<Verdict, String> {
        let _screen = self.screen.lock().await;
        dialog::ask(&self.program, request).await
    }
}

#[interface(name = "org.freedesktop.PolicyKit1.AuthenticationAgent")]
impl Agent {
    /// Returns only once the user authenticated or cancelled.
    async fn begin_authentication(
        &self,
        _action_id: String,
        message: String,
        _icon_name: String,
        _details: HashMap<String, String>,
        cookie: String,
        identities: Vec<Identity>,
    ) -> Result<(), AgentError> {
        let own_uid = account::current_uid();
        let uid = account::preferred(&user_ids(&identities), own_uid);
        let account = uid.and_then(|uid| Some((uid, account::user_name(uid)?)));
        let Some((uid, user)) = account else {
            return Err(AgentError::Failed("no account can authorize this action".to_owned()));
        };
        let (entry, withdrawn) = oneshot::channel();
        self.open.lock().unwrap().insert(cookie.clone(), entry);
        let request = Request { cookie, user, is_own_account: uid == own_uid, message };
        // A withdrawn request drops the `ask` future, which closes its dialog or its place in the queue.
        let result = match select(pin!(self.ask(&request)), withdrawn).await {
            Either::Left((result, _)) => result,
            Either::Right(_) => Ok(Verdict::Cancelled),
        };
        self.open.lock().unwrap().remove(&request.cookie);
        match result {
            Ok(Verdict::Authorized) => Ok(()),
            Ok(Verdict::Cancelled) => Err(AgentError::Cancelled("the dialog was dismissed".to_owned())),
            Err(error) => {
                eprintln!("topbar: polkit dialog: {error}");
                Err(AgentError::Failed(error))
            }
        }
    }

    async fn cancel_authentication(&self, cookie: String) {
        self.open.lock().unwrap().remove(&cookie);
    }
}

async fn session_id(connection: &Connection) -> zbus::Result<String> {
    if let Ok(id) = std::env::var("XDG_SESSION_ID") {
        return Ok(id);
    }
    let path = LoginManagerProxy::new(connection).await?.get_session("auto").await?;
    LoginSessionProxy::builder(connection).path(path).build().await?.id().await
}

/// Language in which polkitd should phrase its messages.
fn locale() -> String {
    let variables = ["LC_ALL", "LC_MESSAGES", "LANG"];
    let set = variables.iter().filter_map(|name| std::env::var(name).ok()).find(|value| !value.is_empty());
    set.unwrap_or_else(|| FALLBACK_LOCALE.to_owned())
}

async fn register(connection: &Connection, session: &str) -> zbus::Result<()> {
    let subject = ("unix-session", HashMap::from([("session-id", Variant::from(session))]));
    AuthorityProxy::new(connection).await?.register_authentication_agent(&subject, &locale(), AGENT_PATH).await
}

async fn serve(connection: &Connection, program: PathBuf) -> zbus::Result<()> {
    let open = OpenRequests::default();
    let agent = Agent { program, open: open.clone(), screen: AsyncMutex::new(()) };
    connection.object_server().at(AGENT_PATH, agent).await?;
    let session = session_id(connection).await?;
    let dbus = DBusProxy::new(connection).await?;
    let mut owners = dbus.receive_name_owner_changed_with_args(&[(0, AUTHORITY_NAME)]).await?;
    register(connection, &session).await?;
    while let Some(change) = owners.next().await {
        let args = change.args()?;
        // Requests die with the polkitd that made them.
        open.lock().unwrap().clear();
        if args.new_owner().is_some() {
            register(connection, &session).await?;
        }
    }
    Ok(())
}

/// Serves until the bus goes away. Without the dialog program, or when another agent (e.g.
/// lxqt-policykit) already serves the session, only this feature is off.
pub async fn run(connection: &Connection) {
    let program = PathBuf::from(launch::sibling_binary(DIALOG_PROGRAM));
    if !program.is_file() {
        return eprintln!("topbar: {DIALOG_PROGRAM} is not installed next to topbar; no password prompts for polkit");
    }
    if let Err(error) = serve(connection, program).await {
        eprintln!("topbar: not serving as polkit agent: {error}");
    }
}
