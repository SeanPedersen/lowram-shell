//! System D-Bus worker thread: shares one system bus connection for all reactive system hooks:
//! - Per-profile lid-switch inhibitor (`UPower.PowerProfiles` + `login1.Manager` + `power.conf`)
//! - Instant Wi-Fi status notifications (`NetworkManager` device and manager state signals)
//! - Instant battery / charger notifications (`UPower` device and daemon property signals)
//! - Instant Bluetooth status tracking (`org.bluez` ObjectManager + Adapter/Device property signals)
//! - polkit authentication agent (`polkit`), as a task of its own
//!
//! Fully reactive: zero polling and zero idle wakeups.

use crate::polkit;
use crate::power_inhibit::{self, LoginManagerProxy, PowerProfilesProxy};
use crate::status::Bluetooth;
use futures_channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use futures_util::stream::{self, BoxStream, StreamExt};
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use std::collections::HashMap;
use zbus::fdo::DBusProxy;
use zbus::message::Type as MessageType;
use zbus::{Connection, MatchRule, MessageStream, OwnedFd, OwnedObjectPath, OwnedVariant, proxy};

const NM_SERVICE: &str = "org.freedesktop.NetworkManager";
const NM_PATH: &str = "/org/freedesktop/NetworkManager";
const NM_DEVICE_INTERFACE: &str = "org.freedesktop.NetworkManager.Device";
const NM_WIFI_KEYS: [&str; 5] = ["WirelessEnabled", "State", "PrimaryConnection", "ActiveConnections", "Connectivity"];

const UPOWER_PATH_NAMESPACE: &str = "/org/freedesktop/UPower";
const UPOWER_INTERFACE: &str = "org.freedesktop.UPower";
const UPOWER_DEVICE_INTERFACE: &str = "org.freedesktop.UPower.Device";
const UPOWER_DEVICE_KEYS: [&str; 3] = ["State", "Percentage", "Online"];

const BLUEZ_SERVICE: &str = "org.bluez";
const BLUEZ_PATH_NAMESPACE: &str = "/org/bluez";
const BLUEZ_ADAPTER_INTERFACE: &str = "org.bluez.Adapter1";
const BLUEZ_DEVICE_INTERFACE: &str = "org.bluez.Device1";
const OBJECT_MANAGER_INTERFACE: &str = "org.freedesktop.DBus.ObjectManager";
const PROPERTIES_INTERFACE: &str = "org.freedesktop.DBus.Properties";

type PropertyMap = HashMap<String, OwnedVariant>;
type ManagedObjects = HashMap<OwnedObjectPath, HashMap<String, PropertyMap>>;

#[proxy(
    interface = "org.freedesktop.DBus.ObjectManager",
    default_service = "org.bluez",
    default_path = "/"
)]
trait BluezObjects {
    fn get_managed_objects(&self) -> zbus::Result<ManagedObjects>;
}

/// Events delivered to the Wayland main loop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SystemEvent {
    WifiChanged,
    BatteryChanged,
    Bluetooth(Bluetooth),
}

enum Input {
    Profile(String),
    ConfigChanged,
    WifiChanged,
    BatteryChanged,
    BluetoothChanged,
}

fn bool_prop(properties: &PropertyMap, key: &str) -> bool {
    properties.get(key).and_then(|value| bool::try_from(value).ok()).unwrap_or(false)
}

fn bluetooth_from_objects(objects: &ManagedObjects) -> Bluetooth {
    let mut any_powered = false;
    let mut any_connected = false;
    for interfaces in objects.values() {
        if interfaces.get(BLUEZ_ADAPTER_INTERFACE).is_some_and(|props| bool_prop(props, "Powered")) {
            any_powered = true;
        }
        if interfaces.get(BLUEZ_DEVICE_INTERFACE).is_some_and(|props| bool_prop(props, "Connected")) {
            any_connected = true;
        }
    }
    match (any_powered, any_connected) {
        (false, _) => Bluetooth::Off,
        (true, true) => Bluetooth::Connected,
        (true, false) => Bluetooth::On,
    }
}

async fn query_bluetooth(bluez: &BluezObjectsProxy<'_>) -> Bluetooth {
    bluez.get_managed_objects().await.map(|objects| bluetooth_from_objects(&objects)).unwrap_or(Bluetooth::Off)
}

/// One-shot synchronous read used by `--dump` preview mode.
pub fn read_bluetooth_once() -> Bluetooth {
    zbus::block_on(async {
        let Ok(connection) = Connection::system().await else { return Bluetooth::Off };
        let Ok(bluez) = BluezObjectsProxy::new(&connection).await else { return Bluetooth::Off };
        query_bluetooth(&bluez).await
    })
}

async fn nm_device_stream(connection: &Connection) -> zbus::Result<BoxStream<'static, Input>> {
    let rule = MatchRule::builder()
        .msg_type(MessageType::Signal)
        .interface(NM_DEVICE_INTERFACE)
        .member("StateChanged")
        .build()?;
    let messages = MessageStream::for_match_rule(rule, connection, None).await?;
    Ok(messages.filter_map(|message| async move { message.ok().map(|_| Input::WifiChanged) }).boxed())
}

async fn nm_manager_stream(connection: &Connection) -> zbus::Result<BoxStream<'static, Input>> {
    let rule = MatchRule::builder()
        .msg_type(MessageType::Signal)
        .interface(PROPERTIES_INTERFACE)
        .member("PropertiesChanged")
        .path(NM_PATH)
        .build()?;
    let messages = MessageStream::for_match_rule(rule, connection, None).await?;
    Ok(messages
        .filter_map(|message| async move {
            let message = message.ok()?;
            let (interface, changed, _): (String, PropertyMap, Vec<String>) = message.body().deserialize().ok()?;
            let relevant = interface == NM_SERVICE && NM_WIFI_KEYS.iter().any(|key| changed.contains_key(*key));
            relevant.then_some(Input::WifiChanged)
        })
        .boxed())
}

/// UPower also reports voltage / rate / update time every few seconds to minutes; those are ignored.
fn is_battery_change(interface: &str, changed: &PropertyMap) -> bool {
    match interface {
        UPOWER_INTERFACE => changed.contains_key("OnBattery"),
        UPOWER_DEVICE_INTERFACE => UPOWER_DEVICE_KEYS.iter().any(|key| changed.contains_key(*key)),
        _ => false,
    }
}

async fn upower_stream(connection: &Connection) -> zbus::Result<BoxStream<'static, Input>> {
    let rule = MatchRule::builder()
        .msg_type(MessageType::Signal)
        .interface(PROPERTIES_INTERFACE)
        .member("PropertiesChanged")
        .path_namespace(UPOWER_PATH_NAMESPACE)
        .build()?;
    let messages = MessageStream::for_match_rule(rule, connection, None).await?;
    Ok(messages
        .filter_map(|message| async move {
            let message = message.ok()?;
            let (interface, changed, _): (String, PropertyMap, Vec<String>) = message.body().deserialize().ok()?;
            is_battery_change(&interface, &changed).then_some(Input::BatteryChanged)
        })
        .boxed())
}

/// Matches `PropertiesChanged` on `/org/bluez/...` without `.sender("org.bluez")` — zbus filters
/// `MessageStream` client-side against the signal's unique sender (`:1.xx`), which never equals a
/// well-known bus name.
async fn bluez_properties_stream(connection: &Connection) -> zbus::Result<BoxStream<'static, Input>> {
    let rule = MatchRule::builder()
        .msg_type(MessageType::Signal)
        .interface(PROPERTIES_INTERFACE)
        .member("PropertiesChanged")
        .path_namespace(BLUEZ_PATH_NAMESPACE)
        .build()?;
    let messages = MessageStream::for_match_rule(rule, connection, None).await?;
    Ok(messages
        .filter_map(|message| async move {
            let message = message.ok()?;
            let (interface, changed, _): (String, PropertyMap, Vec<String>) = message.body().deserialize().ok()?;
            let adapter_power = interface == BLUEZ_ADAPTER_INTERFACE && changed.contains_key("Powered");
            let device_conn = interface == BLUEZ_DEVICE_INTERFACE && changed.contains_key("Connected");
            (adapter_power || device_conn).then_some(Input::BluetoothChanged)
        })
        .boxed())
}

async fn bluez_objects_stream(connection: &Connection) -> zbus::Result<BoxStream<'static, Input>> {
    let rule = MatchRule::builder()
        .msg_type(MessageType::Signal)
        .interface(OBJECT_MANAGER_INTERFACE)
        .path("/")
        .build()?;
    let messages = MessageStream::for_match_rule(rule, connection, None).await?;
    Ok(messages
        .filter_map(|message| async move {
            let message = message.ok()?;
            let relevant = matches!(
                message.header().member().map(|member| member.as_str()),
                Some("InterfacesAdded" | "InterfacesRemoved")
            );
            relevant.then_some(Input::BluetoothChanged)
        })
        .boxed())
}

async fn bluez_owner_stream(connection: &Connection) -> zbus::Result<BoxStream<'static, Input>> {
    let dbus = DBusProxy::new(connection).await?;
    let changes = dbus.receive_name_owner_changed().await?;
    Ok(changes
        .filter_map(|change| async move {
            let args = change.args().ok()?;
            (args.name().as_str() == BLUEZ_SERVICE).then_some(Input::BluetoothChanged)
        })
        .boxed())
}

async fn run(events: Sender<SystemEvent>, config_changed: UnboundedReceiver<()>) -> zbus::Result<()> {
    let connection = Connection::system().await?;
    let ((), result) = futures_util::join!(polkit::run(&connection), forward_events(&connection, events, config_changed));
    result
}

async fn forward_events(connection: &Connection, events: Sender<SystemEvent>, config_changed: UnboundedReceiver<()>) -> zbus::Result<()> {
    let profiles = PowerProfilesProxy::new(connection).await.ok();
    let login = LoginManagerProxy::new(connection).await.ok();
    let mut policy = power_inhibit::read_policy();
    let mut active_profile = match &profiles {
        Some(proxy) => proxy.active_profile().await.unwrap_or_default(),
        None => String::new(),
    };
    let mut held_lock: Option<OwnedFd> = None;
    if let Some(login) = &login {
        power_inhibit::reconcile(login, &mut held_lock, policy.should_inhibit(&active_profile)).await;
    }

    let bluez = BluezObjectsProxy::new(connection).await.ok();
    let mut last_bluetooth = match &bluez {
        Some(proxy) => query_bluetooth(proxy).await,
        None => Bluetooth::Off,
    };
    if last_bluetooth != Bluetooth::Off {
        let _ = events.send(SystemEvent::Bluetooth(last_bluetooth));
    }

    let mut streams: Vec<BoxStream<'_, Input>> = vec![config_changed.map(|()| Input::ConfigChanged).boxed()];
    if let Some(proxy) = &profiles {
        let stream = proxy
            .receive_active_profile_changed()
            .await
            .filter_map(|change| async move { change.get().await.ok().map(Input::Profile) })
            .boxed();
        streams.push(stream);
    }
    if let Ok(stream) = nm_device_stream(connection).await {
        streams.push(stream);
    }
    if let Ok(stream) = nm_manager_stream(connection).await {
        streams.push(stream);
    }
    if let Ok(stream) = upower_stream(connection).await {
        streams.push(stream);
    }
    if let Ok(stream) = bluez_properties_stream(connection).await {
        streams.push(stream);
    }
    if let Ok(stream) = bluez_objects_stream(connection).await {
        streams.push(stream);
    }
    if let Ok(stream) = bluez_owner_stream(connection).await {
        streams.push(stream);
    }
    let mut inputs = stream::select_all(streams);

    while let Some(input) = inputs.next().await {
        match input {
            Input::Profile(profile) => {
                active_profile = profile;
                if let Some(login) = &login {
                    power_inhibit::reconcile(login, &mut held_lock, policy.should_inhibit(&active_profile)).await;
                }
            }
            Input::ConfigChanged => {
                policy = power_inhibit::read_policy();
                if let Some(login) = &login {
                    power_inhibit::reconcile(login, &mut held_lock, policy.should_inhibit(&active_profile)).await;
                }
            }
            Input::WifiChanged => {
                let _ = events.send(SystemEvent::WifiChanged);
            }
            Input::BatteryChanged => {
                let _ = events.send(SystemEvent::BatteryChanged);
            }
            Input::BluetoothChanged => {
                let current = match &bluez {
                    Some(proxy) => query_bluetooth(proxy).await,
                    None => Bluetooth::Off,
                };
                if current != last_bluetooth {
                    last_bluetooth = current;
                    let _ = events.send(SystemEvent::Bluetooth(current));
                }
            }
        }
    }
    Ok(())
}

/// Starts the system-bus worker thread; send `()` on the returned sender whenever `power.conf` changes.
pub fn spawn(events: Sender<SystemEvent>) -> UnboundedSender<()> {
    let (tx, rx) = unbounded();
    std::thread::Builder::new()
        .name("system-bus".to_owned())
        .spawn(move || {
            if let Err(error) = zbus::block_on(run(events, rx)) {
                eprintln!("topbar: system bus disabled: {error}");
            }
        })
        .ok();
    tx
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bool_var(value: bool) -> OwnedVariant {
        OwnedVariant::from(value)
    }

    fn objects(powered: bool, connected: bool) -> ManagedObjects {
        let mut map = ManagedObjects::new();
        let adapter_path = OwnedObjectPath::try_from("/org/bluez/hci0").unwrap();
        let mut adapter_props = PropertyMap::new();
        adapter_props.insert("Powered".to_owned(), bool_var(powered));
        let mut adapter_ifaces = HashMap::new();
        adapter_ifaces.insert(BLUEZ_ADAPTER_INTERFACE.to_owned(), adapter_props);
        map.insert(adapter_path, adapter_ifaces);

        let device_path = OwnedObjectPath::try_from("/org/bluez/hci0/dev_AA_BB").unwrap();
        let mut device_props = PropertyMap::new();
        device_props.insert("Connected".to_owned(), bool_var(connected));
        let mut device_ifaces = HashMap::new();
        device_ifaces.insert(BLUEZ_DEVICE_INTERFACE.to_owned(), device_props);
        map.insert(device_path, device_ifaces);
        map
    }

    #[test]
    fn battery_changes_ignore_periodic_measurements() {
        let changed = |key: &str| PropertyMap::from([(key.to_owned(), bool_var(true))]);
        assert!(is_battery_change(UPOWER_DEVICE_INTERFACE, &changed("State")));
        assert!(is_battery_change(UPOWER_DEVICE_INTERFACE, &changed("Percentage")));
        assert!(is_battery_change(UPOWER_INTERFACE, &changed("OnBattery")));
        assert!(!is_battery_change(UPOWER_DEVICE_INTERFACE, &changed("EnergyRate")));
        assert!(!is_battery_change("org.freedesktop.UPower.PowerProfiles", &changed("ActiveProfile")));
    }

    #[test]
    fn maps_bluez_objects_to_three_states() {
        assert_eq!(bluetooth_from_objects(&objects(false, false)), Bluetooth::Off);
        assert_eq!(bluetooth_from_objects(&objects(false, true)), Bluetooth::Off);
        assert_eq!(bluetooth_from_objects(&objects(true, false)), Bluetooth::On);
        assert_eq!(bluetooth_from_objects(&objects(true, true)), Bluetooth::Connected);
    }
}
