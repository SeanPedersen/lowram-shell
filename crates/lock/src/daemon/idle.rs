//! Idle lock through `ext-idle-notify`, which already honours idle inhibitors (video playback).
//! Battery and AC have separate timeouts; the power source is read when a timeout fires.

use super::lock_and_wait;
use crate::config::Config;
use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::{wl_registry, wl_seat::WlSeat};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, delegate_noop};
use wayland_protocols::ext::idle_notify::v1::client::{
    ext_idle_notification_v1::{Event, ExtIdleNotificationV1},
    ext_idle_notifier_v1::ExtIdleNotifierV1,
};

#[derive(Clone, Copy)]
enum Source {
    Battery,
    Ac,
}

struct Idle;

fn on_battery() -> bool {
    zbus::block_on(async {
        let connection = zbus::Connection::system().await.ok()?;
        let reply = connection
            .call_method(
                Some("org.freedesktop.UPower"),
                "/org/freedesktop/UPower",
                Some("org.freedesktop.DBus.Properties"),
                "Get",
                &("org.freedesktop.UPower", "OnBattery"),
            )
            .await
            .ok()?;
        let value: zbus::OwnedVariant = reply.body().deserialize().ok()?;
        bool::try_from(value).ok()
    })
    .unwrap_or(false)
}

impl Dispatch<ExtIdleNotificationV1, Source> for Idle {
    fn event(_: &mut Self, _: &ExtIdleNotificationV1, event: <ExtIdleNotificationV1 as Proxy>::Event, source: &Source, _: &Connection, _: &QueueHandle<Self>) {
        if !matches!(event, Event::Idled) {
            return;
        }
        if on_battery() == matches!(source, Source::Battery) {
            lock_and_wait(&["--blank"]);
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Idle {
    fn event(_: &mut Self, _: &wl_registry::WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}

delegate_noop!(Idle: ignore WlSeat);
delegate_noop!(Idle: ignore ExtIdleNotifierV1);

/// Blocks for the lifetime of the compositor.
pub fn watch(config: &Config) -> Result<(), String> {
    let connection = Connection::connect_to_env().map_err(|e| e.to_string())?;
    let (globals, mut queue) = registry_queue_init::<Idle>(&connection).map_err(|e| e.to_string())?;
    let qh = queue.handle();
    let seat: WlSeat = globals.bind(&qh, 1..=1, ()).map_err(|e| e.to_string())?;
    let notifier: ExtIdleNotifierV1 = globals.bind(&qh, 1..=1, ()).map_err(|_| "compositor lacks ext-idle-notify".to_owned())?;
    for (timeout, source) in [(config.idle_battery, Source::Battery), (config.idle_ac, Source::Ac)] {
        if let Some(timeout) = timeout {
            let millis = u32::try_from(timeout.as_millis()).unwrap_or(u32::MAX);
            notifier.get_idle_notification(millis, &seat, &qh, source);
        }
    }
    let mut state = Idle;
    loop {
        queue.blocking_dispatch(&mut state).map_err(|e| e.to_string())?;
    }
}
