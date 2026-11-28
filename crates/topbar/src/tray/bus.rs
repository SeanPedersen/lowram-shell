//! The D-Bus worker thread: owns the StatusNotifierWatcher name (or joins an existing watcher),
//! tracks items and their properties, and serves menu and click requests.

use super::menu::{self, Node, Properties};
use super::{IconSource, TrayCommand, TrayEvent, TrayItem};
use futures_channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use futures_util::{StreamExt, stream};
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use zbus::fdo::{DBusProxy, RequestNameFlags};
use zbus::message::Type as MessageType;
use zbus::{OwnedObjectPath, OwnedVariant as OwnedValue};
use zbus::{Connection, MatchRule, MessageStream, interface, proxy};

const WATCHER_NAME: &str = "org.kde.StatusNotifierWatcher";
const WATCHER_PATH: &str = "/StatusNotifierWatcher";
const ITEM_INTERFACE: &str = "org.kde.StatusNotifierItem";
const DEFAULT_ITEM_PATH: &str = "/StatusNotifierItem";
const MENU_ROOT_ID: i32 = 0;
const MENU_FULL_DEPTH: i32 = -1;
const CLICKED_EVENT: &str = "clicked";

#[proxy(interface = "org.kde.StatusNotifierItem", assume_defaults = false)]
trait Item {
    fn activate(&self, x: i32, y: i32) -> zbus::Result<()>;
    fn context_menu(&self, x: i32, y: i32) -> zbus::Result<()>;
    #[zbus(property)]
    fn title(&self) -> zbus::Result<String>;
    #[zbus(property)]
    fn id(&self) -> zbus::Result<String>;
    #[zbus(property)]
    fn icon_name(&self) -> zbus::Result<String>;
    #[zbus(property)]
    fn icon_theme_path(&self) -> zbus::Result<String>;
    #[zbus(property)]
    fn icon_pixmap(&self) -> zbus::Result<Vec<(i32, i32, Vec<u8>)>>;
    #[zbus(property)]
    fn menu(&self) -> zbus::Result<OwnedObjectPath>;
    #[zbus(property)]
    fn item_is_menu(&self) -> zbus::Result<bool>;
}

#[proxy(interface = "com.canonical.dbusmenu", assume_defaults = false)]
trait DbusMenu {
    fn get_layout(
        &self,
        parent_id: i32,
        recursion_depth: i32,
        property_names: &[&str],
    ) -> zbus::Result<(u32, (i32, Properties, Vec<OwnedValue>))>;
    fn about_to_show(&self, id: i32) -> zbus::Result<bool>;
    fn event(&self, id: i32, event_id: &str, data: &zbus::Variant<'_>, timestamp: u32) -> zbus::Result<()>;
}

#[proxy(
    interface = "org.kde.StatusNotifierWatcher",
    default_service = "org.kde.StatusNotifierWatcher",
    default_path = "/StatusNotifierWatcher"
)]
trait Watcher {
    fn register_status_notifier_host(&self, service: &str) -> zbus::Result<()>;
    #[zbus(property)]
    fn registered_status_notifier_items(&self) -> zbus::Result<Vec<String>>;
    #[zbus(signal)]
    fn status_notifier_item_registered(&self, service: &str) -> zbus::Result<()>;
    #[zbus(signal)]
    fn status_notifier_item_unregistered(&self, service: &str) -> zbus::Result<()>;
}

/// Internal bus-side messages merged into one stream.
enum Input {
    Registered { service: String, sender: Option<String> },
    Unregistered(String),
    NameLost(String),
    ItemSignal { owner: String },
    Command(TrayCommand),
}

struct WatcherService {
    items: Vec<String>,
    inputs: UnboundedSender<Input>,
}

#[interface(name = "org.kde.StatusNotifierWatcher")]
impl WatcherService {
    async fn register_status_notifier_item(
        &mut self,
        service: &str,
        #[zbus(header)] header: zbus::message::Header<'_>,
        #[zbus(signal_emitter)] emitter: zbus::object_server::SignalEmitter<'_>,
    ) -> zbus::fdo::Result<()> {
        let sender = header.sender().map(|name| name.to_string());
        let key = normalize_service(service, sender.as_deref());
        if !self.items.contains(&key) {
            self.items.push(key.clone());
            let _ = self.inputs.unbounded_send(Input::Registered { service: service.to_owned(), sender });
            let _ = Self::status_notifier_item_registered(&emitter, &key).await;
        }
        Ok(())
    }

    fn register_status_notifier_host(&self, _service: &str) {}

    #[zbus(property)]
    fn registered_status_notifier_items(&self) -> Vec<String> {
        self.items.clone()
    }

    #[zbus(property)]
    fn is_status_notifier_host_registered(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn protocol_version(&self) -> i32 {
        0
    }

    #[zbus(signal)]
    async fn status_notifier_item_registered(emitter: &zbus::object_server::SignalEmitter<'_>, service: &str) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn status_notifier_item_unregistered(emitter: &zbus::object_server::SignalEmitter<'_>, service: &str) -> zbus::Result<()>;
}

/// `service` is either a bus name or an object path; paths belong to the message sender.
fn normalize_service(service: &str, sender: Option<&str>) -> String {
    if service.starts_with('/') {
        return format!("{}{service}", sender.unwrap_or_default());
    }
    if service.contains('/') {
        return service.to_owned();
    }
    format!("{service}{DEFAULT_ITEM_PATH}")
}

const AYATANA_PATH_PREFIX: &str = "/org/ayatana/";

fn split_key(key: &str) -> (&str, &str) {
    key.find('/').map_or((key, DEFAULT_ITEM_PATH), |at| key.split_at(at))
}

struct Tracked {
    key: String,
    /// Unique bus name, to match incoming signals and owner changes.
    owner: String,
    last: Option<TrayItem>,
}

struct Worker {
    connection: Connection,
    events: Sender<TrayEvent>,
    tracked: Vec<Tracked>,
}

async fn item_proxy<'a>(connection: &'a Connection, key: &'a str) -> zbus::Result<ItemProxy<'a>> {
    let (destination, path) = split_key(key);
    ItemProxy::builder(connection).destination(destination).path(path).cache_properties(zbus::proxy::CacheProperties::No).build().await
}

async fn menu_proxy<'a>(connection: &'a Connection, key: &'a str, menu_path: &'a str) -> zbus::Result<DbusMenuProxy<'a>> {
    let (destination, _) = split_key(key);
    DbusMenuProxy::builder(connection).destination(destination).path(menu_path).cache_properties(zbus::proxy::CacheProperties::No).build().await
}

async fn read_item(connection: &Connection, key: &str) -> Option<TrayItem> {
    let proxy = item_proxy(connection, key).await.ok()?;
    // An item that answers neither property is gone (or never was one).
    if proxy.title().await.is_err() && proxy.icon_name().await.is_err() {
        return None;
    }
    let largest_pixmap = proxy.icon_pixmap().await.unwrap_or_default().into_iter().max_by_key(|(width, height, _)| width * height);
    let icon = IconSource {
        name: proxy.icon_name().await.unwrap_or_default(),
        theme_path: proxy.icon_theme_path().await.unwrap_or_default(),
        pixmap: largest_pixmap.map(|(width, height, bytes)| (width.max(0) as u32, height.max(0) as u32, bytes)),
    };
    let menu_path = proxy.menu().await.ok().map(|path| path.to_string()).unwrap_or_default();
    Some(TrayItem {
        key: key.to_owned(),
        title: proxy.title().await.unwrap_or_default(),
        app_id: proxy.id().await.unwrap_or_default(),
        activate_is_noop: split_key(key).1.starts_with(AYATANA_PATH_PREFIX),
        icon,
        has_menu: !menu_path.is_empty() && menu_path != "/",
        menu_only: proxy.item_is_menu().await.unwrap_or(false),
    })
}

fn parse_node(id: i32, properties: Properties, children: Vec<OwnedValue>) -> Node {
    let children = children
        .into_iter()
        .filter_map(|child| {
            let (child_id, child_properties, grandchildren) =
                <(i32, Properties, Vec<OwnedValue>)>::try_from(child).ok()?;
            Some(parse_node(child_id, child_properties, grandchildren))
        })
        .collect();
    Node { id, properties, children }
}

impl Worker {
    fn send(&self, event: TrayEvent) {
        let _ = self.events.send(event);
    }

    async fn owner_of(&self, service: &str, sender: Option<&str>) -> String {
        let key = normalize_service(service, sender);
        let destination = split_key(&key).0;
        if destination.starts_with(':') {
            return destination.to_owned();
        }
        let Ok(dbus) = DBusProxy::new(&self.connection).await else { return destination.to_owned() };
        let Ok(name) = zbus::names::BusName::try_from(destination) else { return destination.to_owned() };
        dbus.get_name_owner(name).await.map_or_else(|_| destination.to_owned(), |owner| owner.to_string())
    }

    async fn add(&mut self, service: &str, sender: Option<&str>) {
        let key = normalize_service(service, sender);
        if self.tracked.iter().any(|tracked| tracked.key == key) {
            return;
        }
        let owner = self.owner_of(service, sender).await;
        let last = read_item(&self.connection, &key).await;
        if let Some(item) = &last {
            self.send(TrayEvent::Upsert(item.clone()));
        }
        self.tracked.push(Tracked { key, owner, last });
    }

    /// Drops the owner's items from the watcher's own registry so its property stays accurate.
    async fn forget_in_watcher(&self, owner: &str) {
        let Ok(interface) = self.connection.object_server().interface::<_, WatcherService>(WATCHER_PATH).await else { return };
        let prefix = format!("{owner}/");
        interface.get_mut().await.items.retain(|key| !key.starts_with(&prefix));
    }

    fn remove_where(&mut self, matches: impl Fn(&Tracked) -> bool) {
        let (gone, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.tracked).into_iter().partition(|tracked| matches(tracked));
        self.tracked = kept;
        for tracked in gone {
            self.send(TrayEvent::Remove(tracked.key));
        }
    }

    async fn refresh_owner(&mut self, owner: &str) {
        for index in 0..self.tracked.len() {
            if self.tracked[index].owner != owner {
                continue;
            }
            let fresh = read_item(&self.connection, &self.tracked[index].key).await;
            if fresh == self.tracked[index].last {
                continue;
            }
            if let Some(item) = &fresh {
                self.send(TrayEvent::Upsert(item.clone()));
            }
            self.tracked[index].last = fresh;
        }
    }

    async fn fetch_menu(&self, key: &str) {
        let Some(item) = self.tracked.iter().find(|tracked| tracked.key == key).and_then(|tracked| tracked.last.as_ref()) else { return };
        let Ok(menu_path) = item_proxy(&self.connection, key).await.map(|proxy| async move { proxy.menu().await }) else { return };
        let Ok(menu_path) = menu_path.await else { return };
        let _ = item;
        let Ok(proxy) = menu_proxy(&self.connection, key, menu_path.as_str()).await else { return };
        let _ = proxy.about_to_show(MENU_ROOT_ID).await;
        let Ok((_, (id, properties, children))) = proxy.get_layout(MENU_ROOT_ID, MENU_FULL_DEPTH, &[]).await else { return };
        let entries = menu::flatten(&parse_node(id, properties, children));
        self.send(TrayEvent::Menu { key: key.to_owned(), entries });
    }

    async fn click_menu(&self, key: &str, id: i32) {
        let Ok(item) = item_proxy(&self.connection, key).await else { return };
        let Ok(menu_path) = item.menu().await else { return };
        let Ok(proxy) = menu_proxy(&self.connection, key, menu_path.as_str()).await else { return };
        let _ = proxy.event(id, CLICKED_EVENT, &zbus::Variant::from(0i32), 0).await;
    }

    async fn command(&self, command: TrayCommand) {
        match command {
            TrayCommand::Activate { key, x, y } => {
                if let Ok(proxy) = item_proxy(&self.connection, &key).await {
                    let _ = proxy.activate(x, y).await;
                }
            }
            TrayCommand::ContextMenu { key, x, y } => {
                if let Ok(proxy) = item_proxy(&self.connection, &key).await {
                    let _ = proxy.context_menu(x, y).await;
                }
            }
            TrayCommand::FetchMenu { key } => self.fetch_menu(&key).await,
            TrayCommand::MenuClick { key, id } => self.click_menu(&key, id).await,
        }
    }
}

type InputStream = stream::BoxStream<'static, Input>;

/// Becomes the watcher when the name is free, else joins the existing one as a host.
/// Returns the items already registered and, in host mode, the stream of watcher signals.
async fn start_watcher(connection: &Connection, inputs: &UnboundedSender<Input>) -> (Vec<String>, InputStream) {
    let no_signals = || stream::empty().boxed();
    let service = WatcherService { items: Vec::new(), inputs: inputs.clone() };
    let served = connection.object_server().at(WATCHER_PATH, service).await.is_ok();
    let owns_name = served && connection.request_name_with_flags(WATCHER_NAME, RequestNameFlags::DO_NOT_QUEUE).await.is_ok();
    if owns_name {
        return (Vec::new(), no_signals());
    }
    let Ok(watcher) = WatcherProxy::new(connection).await else { return (Vec::new(), no_signals()) };
    let _ = watcher.register_status_notifier_host(&format!("org.kde.StatusNotifierHost-{}", std::process::id())).await;
    let items = watcher.registered_status_notifier_items().await.unwrap_or_default();
    let (Ok(registered), Ok(unregistered)) =
        (watcher.receive_status_notifier_item_registered().await, watcher.receive_status_notifier_item_unregistered().await)
    else {
        return (items, no_signals());
    };
    let registered = registered
        .filter_map(|signal| async move { signal.args().ok().map(|args| Input::Registered { service: args.service.to_owned(), sender: None }) });
    let unregistered = unregistered.filter_map(|signal| async move { signal.args().ok().map(|args| Input::Unregistered(args.service.to_owned())) });
    (items, stream::select(registered, unregistered).boxed())
}

async fn item_signal_stream(connection: &Connection) -> zbus::Result<impl stream::Stream<Item = Input> + use<>> {
    let rule = MatchRule::builder().msg_type(MessageType::Signal).interface(ITEM_INTERFACE).build()?;
    let messages = MessageStream::for_match_rule(rule, connection, None).await?;
    Ok(messages.filter_map(|message| async move {
        let message = message.ok()?;
        let owner = message.header().sender()?.to_string();
        Some(Input::ItemSignal { owner })
    }))
}

async fn name_lost_stream(connection: &Connection) -> zbus::Result<impl stream::Stream<Item = Input> + use<>> {
    let dbus = DBusProxy::new(connection).await?;
    let changes = dbus.receive_name_owner_changed().await?;
    Ok(changes.filter_map(|change| async move {
        let args = change.args().ok()?;
        args.new_owner().is_none().then(|| Input::NameLost(args.name().to_string()))
    }))
}

async fn run(events: Sender<TrayEvent>, commands: UnboundedReceiver<TrayCommand>) -> zbus::Result<()> {
    let connection = Connection::session().await?;
    let (input_tx, input_rx) = unbounded::<Input>();
    let (existing, host_signals) = start_watcher(&connection, &input_tx).await;
    let mut worker = Worker { connection: connection.clone(), events, tracked: Vec::new() };
    for service in existing {
        worker.add(&service, None).await;
    }
    let mut inputs = stream::select(
        stream::select(input_rx, commands.map(Input::Command)),
        stream::select(
            stream::select(item_signal_stream(&connection).await?.boxed(), name_lost_stream(&connection).await?.boxed()),
            host_signals,
        ),
    );
    while let Some(input) = inputs.next().await {
        match input {
            Input::Registered { service, sender } => worker.add(&service, sender.as_deref()).await,
            Input::Unregistered(service) => {
                let key = normalize_service(&service, None);
                worker.remove_where(|tracked| tracked.key == key);
            }
            Input::NameLost(name) => {
                worker.remove_where(|tracked| tracked.owner == name || tracked.key.starts_with(&name));
                worker.forget_in_watcher(&name).await;
            }
            Input::ItemSignal { owner } => worker.refresh_owner(&owner).await,
            Input::Command(command) => worker.command(command).await,
        }
    }
    Ok(())
}

/// Starts the worker thread; the returned sender carries commands to it.
pub fn spawn(events: Sender<TrayEvent>) -> UnboundedSender<TrayCommand> {
    let (command_tx, command_rx) = unbounded();
    std::thread::Builder::new()
        .name("tray-bus".to_owned())
        .spawn(move || {
            if let Err(error) = zbus::block_on(run(events, command_rx)) {
                eprintln!("topbar: tray disabled: {error}");
            }
        })
        .ok();
    command_tx
}

