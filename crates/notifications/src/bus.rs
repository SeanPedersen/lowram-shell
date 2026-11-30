//! D-Bus side: serves `org.freedesktop.Notifications` (spec 1.2) on a worker thread.
//! Incoming notifications are parsed (markup stripped, icon decoded) here and handed to the
//! Wayland loop as ready `Notification`s; the loop sends back signals to emit.

use crate::icon::{self, ImageData};
use crate::markup;
use crate::model::{Action, Notification, Urgency};
use futures_channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use futures_util::StreamExt;
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::collections::HashMap;
use zbus::fdo::{RequestNameFlags, RequestNameReply};
use zbus::object_server::SignalEmitter;
use zbus::{Connection, OwnedVariant, interface};

const BUS_NAME: &str = "org.freedesktop.Notifications";
const OBJECT_PATH: &str = "/org/freedesktop/Notifications";
const SERVER_NAME: &str = "lowram-notifications";
const SERVER_VENDOR: &str = "lowram-shell";
const SPEC_VERSION: &str = "1.2";
const CAPABILITIES: [&str; 4] = ["actions", "body", "body-markup", "icon-static"];

/// Messages from the D-Bus thread to the Wayland loop.
pub enum Event {
    Notify(Notification),
    Close(u32),
    Failed(String),
}

#[derive(Clone, Copy)]
pub enum CloseReason {
    Expired = 1,
    Dismissed = 2,
    Requested = 3,
}

/// Signals the Wayland loop asks the D-Bus thread to emit.
pub enum Signal {
    Closed { id: u32, reason: CloseReason },
    /// Emitted as ActivationToken (if any), ActionInvoked, then NotificationClosed when `close`.
    Action { id: u32, key: String, token: Option<String>, close: bool },
}

struct Server {
    next_id: u32,
    events: Sender<Event>,
}

impl Server {
    fn allocate_id(&mut self, replaces_id: u32) -> u32 {
        if replaces_id != 0 {
            return replaces_id;
        }
        self.next_id = self.next_id.checked_add(1).unwrap_or(1);
        self.next_id
    }
}

fn take<T: TryFrom<OwnedVariant>>(hints: &mut HashMap<String, OwnedVariant>, keys: &[&str]) -> Option<T> {
    keys.iter().find_map(|key| hints.remove(*key)).and_then(|value| T::try_from(value).ok())
}

/// Flat `[key, label, key, label, ...]` list of the spec.
fn parse_actions(flat: Vec<String>) -> Vec<Action> {
    flat.chunks_exact(2).map(|pair| Action { key: pair[0].clone(), label: markup::to_plain(&pair[1]) }).collect()
}

#[interface(name = "org.freedesktop.Notifications")]
impl Server {
    fn get_capabilities(&self) -> Vec<&str> {
        CAPABILITIES.to_vec()
    }

    #[zbus(out_args("name", "vendor", "version", "spec_version"))]
    fn get_server_information(&self) -> (&str, &str, &str, &str) {
        (SERVER_NAME, SERVER_VENDOR, env!("CARGO_PKG_VERSION"), SPEC_VERSION)
    }

    #[allow(clippy::too_many_arguments)]
    fn notify(
        &mut self,
        app_name: String,
        replaces_id: u32,
        app_icon: String,
        summary: String,
        body: String,
        actions: Vec<String>,
        mut hints: HashMap<String, OwnedVariant>,
        expire_timeout: i32,
    ) -> u32 {
        let id = self.allocate_id(replaces_id);
        let urgency = take::<u8>(&mut hints, &["urgency"]).map_or(Urgency::Normal, Urgency::from_byte);
        let resident = take::<bool>(&mut hints, &["resident"]).unwrap_or(false);
        let image_data = take::<ImageData>(&mut hints, &["image-data", "image_data", "icon_data"]);
        let image_path = take::<String>(&mut hints, &["image-path", "image_path"]);
        let desktop_entry = take::<String>(&mut hints, &["desktop-entry"]);
        let icon = icon::resolve(image_data, image_path.as_deref(), &app_icon, desktop_entry.as_deref());
        let notification = Notification::new(
            id,
            app_name,
            markup::to_plain(&summary),
            markup::to_plain(&body),
            parse_actions(actions),
            urgency,
            resident,
            icon,
            expire_timeout,
        );
        let _ = self.events.send(Event::Notify(notification));
        id
    }

    fn close_notification(&self, id: u32) {
        let _ = self.events.send(Event::Close(id));
    }

    #[zbus(signal)]
    async fn notification_closed(emitter: &SignalEmitter<'_>, id: u32, reason: u32) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn action_invoked(emitter: &SignalEmitter<'_>, id: u32, action_key: &str) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn activation_token(emitter: &SignalEmitter<'_>, id: u32, activation_token: &str) -> zbus::Result<()>;
}

async fn emit(emitter: &SignalEmitter<'_>, signal: Signal) -> zbus::Result<()> {
    match signal {
        Signal::Closed { id, reason } => Server::notification_closed(emitter, id, reason as u32).await,
        Signal::Action { id, key, token, close } => {
            if let Some(token) = token {
                Server::activation_token(emitter, id, &token).await?;
            }
            Server::action_invoked(emitter, id, &key).await?;
            if close {
                Server::notification_closed(emitter, id, CloseReason::Dismissed as u32).await?;
            }
            Ok(())
        }
    }
}

async fn run(events: Sender<Event>, mut signals: UnboundedReceiver<Signal>) -> Result<(), String> {
    let connection = Connection::session().await.map_err(|e| e.to_string())?;
    let server = Server { next_id: 0, events };
    connection.object_server().at(OBJECT_PATH, server).await.map_err(|e| e.to_string())?;
    let reply = connection.request_name_with_flags(BUS_NAME, RequestNameFlags::DO_NOT_QUEUE).await;
    if !matches!(reply, Ok(RequestNameReply::PrimaryOwner | RequestNameReply::AlreadyOwner)) {
        return Err(format!("{BUS_NAME} is owned by another notification daemon (mako?)"));
    }
    let emitter = SignalEmitter::new(&connection, OBJECT_PATH).map_err(|e| e.to_string())?;
    while let Some(signal) = signals.next().await {
        let _ = emit(&emitter, signal).await;
    }
    Ok(())
}

/// Starts the D-Bus thread; the returned sender carries signals to emit.
pub fn spawn(events: Sender<Event>) -> UnboundedSender<Signal> {
    let (signal_tx, signal_rx) = unbounded();
    let failures = events.clone();
    std::thread::Builder::new()
        .name("notifications-bus".to_owned())
        .spawn(move || {
            if let Err(error) = zbus::block_on(run(events, signal_rx)) {
                let _ = failures.send(Event::Failed(error));
            }
        })
        .ok();
    signal_tx
}
