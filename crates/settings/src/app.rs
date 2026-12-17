//! Wayland side: xdg-toplevel window, input, shm buffer and the calloop event loop.
//! Backend calls run on short-lived threads and report back through a channel.
//! The process exits when the window closes, so nothing stays resident.

use crate::autostart::{self, AutostartState};
use crate::bluetooth::{self, BluetoothState};
use crate::model::{Command, Hit, Model, Page};
use crate::power::{self, PowerState};
use crate::render;
use crate::theme::{DEFAULT_HEIGHT, DEFAULT_WIDTH, MIN_HEIGHT, MIN_WIDTH, ROW_HEIGHT};
use crate::ui::{self, Layout, Painter};
use crate::wifi::{self, ConnectError, ConnectFailure, WifiState};
use gfx::{Fonts, Icons, Pixmap};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    data_device_manager::{
        DataDeviceManagerState, WritePipe,
        data_device::{DataDevice, DataDeviceHandler},
        data_offer::{DataOfferHandler, DragOffer},
        data_source::{CopyPasteSource, DataSourceHandler},
    },
    delegate_compositor, delegate_data_device, delegate_keyboard, delegate_output, delegate_pointer, delegate_registry,
    delegate_seat, delegate_shm, delegate_xdg_shell, delegate_xdg_window,
    output::{OutputHandler, OutputState},
    reexports::{
        calloop::{
            EventLoop, LoopHandle,
            channel::{self, Event as ChannelEvent, Sender},
            timer::{TimeoutAction, Timer},
        },
        calloop_wayland_source::WaylandSource,
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        Capability, SeatHandler, SeatState,
        keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers, RawModifiers},
        pointer::{BTN_LEFT, CursorIcon, PointerEvent, PointerEventKind, PointerHandler, ThemeSpec, ThemedPointer},
    },
    shell::{
        WaylandSurface,
        xdg::{
            XdgShell,
            window::{Window, WindowConfigure, WindowDecorations, WindowHandler},
        },
    },
    shm::{Shm, ShmHandler, slot::SlotPool},
};
use std::io::Write;
use std::num::NonZeroU32;
use std::thread;
use std::time::{Duration, Instant};
use wayland_client::{
    Connection, QueueHandle,
    globals::registry_queue_init,
    protocol::{wl_data_device::WlDataDevice, wl_data_device_manager::DndAction, wl_data_source::WlDataSource, wl_keyboard, wl_output, wl_pointer, wl_seat, wl_shm, wl_surface},
};

const POLL_INTERVAL: Duration = Duration::from_secs(2);
/// The autostart read scans /proc and spawns two systemctl calls, so it is polled lazily.
const AUTOSTART_POLL_INTERVAL: Duration = Duration::from_secs(10);
/// Background polls are skipped while the user is scrolling so they never compete with frames.
const SCROLL_IDLE: Duration = Duration::from_millis(800);
const REFRESH_DELAY: Duration = Duration::from_millis(600);
const POOL_BUFFER_COUNT: usize = 2;
const SCROLL_NOTCH_ROWS: f32 = 0.75;
const APP_ID: &str = "lowram-settings";

enum Msg {
    Wifi(WifiState),
    Bluetooth(BluetoothState),
    Power(PowerState),
    Autostart(AutostartState),
    Finished { result: Result<String, String>, refresh: Page },
    ScanFinished { page: Page, result: Result<(), String> },
    Password { ssid: String, result: Result<String, String> },
    /// Ok carries the status text and diagnostic output from any recovered failure.
    WifiConnected { ssid: String, result: Result<(String, String), ConnectFailure> },
}

struct Surface {
    window: Window,
    pool: SlotPool,
    pixmap: Pixmap,
    size: (u32, u32),
    configured: bool,
}

/// Text offered on the clipboard; the compositor pulls it through `send_request` while the source lives.
struct Clipboard {
    /// Held only to keep the selection alive; dropping it destroys the source.
    source: CopyPasteSource,
    text: String,
}

const CLIPBOARD_MIME_TYPES: [&str; 4] = ["text/plain;charset=utf-8", "text/plain", "UTF8_STRING", "STRING"];

struct App {
    data_device_manager: Option<DataDeviceManagerState>,
    data_device: Option<DataDevice>,
    clipboard: Option<Clipboard>,
    last_serial: u32,
    last_scroll: Option<Instant>,
    /// A frame callback is outstanding: further redraw requests are coalesced into one.
    frame_pending: bool,
    redraw_queued: bool,
    autostart_in_flight: bool,
    qh: QueueHandle<App>,
    registry_state: RegistryState,
    seat_state: SeatState,
    output_state: OutputState,
    compositor: CompositorState,
    shm: Shm,
    loop_handle: LoopHandle<'static, App>,
    messages: Sender<Msg>,
    fonts: Fonts,
    icons: Icons,
    model: Model,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    pointer: Option<ThemedPointer>,
    surface: Surface,
    scale: i32,
    exit: bool,
}

pub fn run(page: Page) -> Result<(), String> {
    let connection = Connection::connect_to_env().map_err(|e| e.to_string())?;
    let (globals, event_queue) = registry_queue_init(&connection).map_err(|e| e.to_string())?;
    let qh = event_queue.handle();
    let mut event_loop: EventLoop<App> = EventLoop::try_new().map_err(|e| e.to_string())?;
    let loop_handle = event_loop.handle();
    WaylandSource::new(connection.clone(), event_queue).insert(loop_handle.clone()).map_err(|e| e.to_string())?;

    let (messages, receiver) = channel::channel::<Msg>();
    loop_handle
        .insert_source(receiver, |event, _, app| {
            if let ChannelEvent::Msg(message) = event {
                app.on_message(message);
            }
        })
        .map_err(|e| e.to_string())?;

    let compositor = CompositorState::bind(&globals, &qh).map_err(|e| e.to_string())?;
    let xdg_shell = XdgShell::bind(&globals, &qh).map_err(|_| "compositor lacks xdg-shell".to_owned())?;
    let shm = Shm::bind(&globals, &qh).map_err(|e| e.to_string())?;
    let wl_surface = compositor.create_surface(&qh);
    let window = xdg_shell.create_window(wl_surface, WindowDecorations::RequestServer, &qh);
    window.set_title("Settings");
    window.set_app_id(APP_ID);
    window.set_min_size(Some((MIN_WIDTH, MIN_HEIGHT)));
    window.commit();
    let size = (DEFAULT_WIDTH, DEFAULT_HEIGHT);
    let surface = Surface {
        window,
        pool: SlotPool::new(1, &shm).map_err(|e| e.to_string())?,
        pixmap: Pixmap::new(size.0, size.1).ok_or("pixmap size")?,
        size,
        configured: false,
    };

    let mut app = App {
        data_device_manager: DataDeviceManagerState::bind(&globals, &qh).ok(),
        data_device: None,
        clipboard: None,
        last_serial: 0,
        last_scroll: None,
        frame_pending: false,
        redraw_queued: false,
        autostart_in_flight: false,
        qh: qh.clone(),
        registry_state: RegistryState::new(&globals),
        seat_state: SeatState::new(&globals, &qh),
        output_state: OutputState::new(&globals, &qh),
        compositor,
        shm,
        loop_handle,
        messages,
        fonts: render::load_fonts()?,
        icons: render::load_icons(),
        model: Model::new(page),
        keyboard: None,
        pointer: None,
        surface,
        scale: 1,
        exit: false,
    };
    app.on_page_opened();
    app.start_polling();
    while !app.exit {
        event_loop.dispatch(None, &mut app).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Copies the pixmap into a fresh shm buffer and commits it. `Abgr8888` has the same byte order
/// as the pixmap (plain memcpy); compositors without it get a red/blue swizzle into `Argb8888`.
fn present(surface: &mut Surface, scale: i32, native_rgba: bool, qh: &QueueHandle<App>) -> bool {
    let (width, height) = (surface.pixmap.width() as i32, surface.pixmap.height() as i32);
    let format = if native_rgba { wl_shm::Format::Abgr8888 } else { wl_shm::Format::Argb8888 };
    let Ok((buffer, canvas)) = surface.pool.create_buffer(width, height, width * 4, format) else {
        return false;
    };
    // SlotPool rounds each slot up to 64 bytes. Only the image bytes belong to this frame.
    let pixels = surface.pixmap.data();
    let canvas = &mut canvas[..pixels.len()];
    if native_rgba {
        canvas.copy_from_slice(pixels);
    } else {
        for (dst, src) in canvas.chunks_exact_mut(4).zip(pixels.chunks_exact(4)) {
            dst.copy_from_slice(&[src[2], src[1], src[0], src[3]]);
        }
    }
    let wl_surface = surface.window.wl_surface();
    if buffer.attach_to(wl_surface).is_err() {
        return false;
    }
    wl_surface.set_buffer_scale(scale);
    wl_surface.damage_buffer(0, 0, width, height);
    wl_surface.frame(qh, wl_surface.clone());
    surface.window.commit();
    true
}

/// Layout with the scroll offset clamped to the content (content may have shrunk).
fn current_layout(model: &mut Model, size: (u32, u32), fonts: &Fonts) -> (Vec<crate::model::Row>, Layout) {
    let rows = if model.logs_open { Vec::new() } else { model.rows() };
    let size = (size.0 as f32, size.1 as f32);
    let layout = ui::layout(model, &rows, size, fonts);
    let scroll = model.scroll_offset();
    if *scroll <= layout.max_scroll {
        return (rows, layout);
    }
    *scroll = layout.max_scroll;
    let layout = ui::layout(model, &rows, size, fonts);
    (rows, layout)
}

impl App {
    fn layout(&mut self) -> (Vec<crate::model::Row>, Layout) {
        current_layout(&mut self.model, self.surface.size, &self.fonts)
    }

    /// Redraw request: paints at once, or is coalesced while the compositor still owes a frame
    /// callback (otherwise wheel bursts queue more full-window buffers than it can consume).
    fn draw(&mut self) {
        if self.frame_pending {
            self.redraw_queued = true;
            return;
        }
        self.paint_frame();
    }

    fn paint_frame(&mut self) {
        if !self.surface.configured {
            return;
        }
        self.redraw_queued = false;
        let (rows, layout) = self.layout();
        let mut painter = Painter { pixmap: &mut self.surface.pixmap, fonts: &self.fonts, icons: &mut self.icons, scale: self.scale as f32 };
        ui::paint(&mut painter, &self.model, &rows, &layout);
        let native_rgba = self.shm.formats().contains(&wl_shm::Format::Abgr8888);
        self.frame_pending = present(&mut self.surface, self.scale, native_rgba, &self.qh);
    }

    fn resize(&mut self, size: (u32, u32)) {
        let scale = self.scale as u32;
        let Some(pixmap) = Pixmap::new(size.0 * scale, size.1 * scale) else { return };
        let buffer_bytes = pixmap.data().len();
        if let Ok(pool) = SlotPool::new(buffer_bytes * POOL_BUFFER_COUNT, &self.shm) {
            self.surface.pool = pool;
        }
        self.surface.pixmap = pixmap;
        self.surface.size = size;
    }

    fn spawn(&self, work: impl FnOnce() -> Msg + Send + 'static) {
        let messages = self.messages.clone();
        thread::spawn(move || {
            let _ = messages.send(work());
        });
    }

    fn refresh(&mut self) {
        match self.model.page {
            Page::Wifi => self.spawn(|| Msg::Wifi(wifi::read_state())),
            Page::Bluetooth => self.spawn(|| Msg::Bluetooth(bluetooth::read_state())),
            Page::Power => self.spawn(|| Msg::Power(power::read_state())),
            Page::Autostart if self.autostart_in_flight => {}
            Page::Autostart => {
                self.autostart_in_flight = true;
                self.spawn(|| Msg::Autostart(autostart::read_state()));
            }
        }
    }

    fn scrolled_recently(&self) -> bool {
        self.last_scroll.is_some_and(|at| at.elapsed() < SCROLL_IDLE)
    }

    fn refresh_soon(&self) {
        let _ = self.loop_handle.insert_source(Timer::from_duration(REFRESH_DELAY), |_, _, app| {
            app.refresh();
            TimeoutAction::Drop
        });
    }

    /// Only the visible page is polled; external changes (other tools, signal drift) show up here.
    fn start_polling(&self) {
        let _ = self.loop_handle.insert_source(Timer::from_duration(POLL_INTERVAL), |_, _, app| {
            let interval = if app.model.page == Page::Autostart { AUTOSTART_POLL_INTERVAL } else { POLL_INTERVAL };
            if !app.scrolled_recently() {
                app.refresh();
            }
            TimeoutAction::ToDuration(interval)
        });
    }

    fn on_page_opened(&mut self) {
        self.refresh();
        self.start_scan();
    }

    /// Radio pages scan for networks / devices; other pages just re-read their state.
    fn start_scan(&mut self) {
        let page = self.model.page;
        if !page.has_radio() || self.model.scanning[page.index()] || !self.model.radio_enabled() {
            return;
        }
        self.model.scanning[page.index()] = true;
        self.spawn(move || {
            let result = match page {
                Page::Wifi => wifi::rescan(),
                Page::Bluetooth => bluetooth::scan(),
                Page::Power | Page::Autostart => Ok(()),
            };
            Msg::ScanFinished { page, result }
        });
    }

    fn on_message(&mut self, message: Msg) {
        if matches!(message, Msg::Autostart(_)) {
            self.autostart_in_flight = false;
        }
        match message {
            Msg::Wifi(state) if self.model.wifi.as_ref() != Some(&state) => {
                let first_read = self.model.wifi.is_none();
                let row_order_changed = self.model.wifi.as_ref().is_some_and(|wifi| {
                    !wifi.networks.iter().map(|n| (&n.ssid, &n.profile_uuid)).eq(state.networks.iter().map(|n| (&n.ssid, &n.profile_uuid)))
                });
                if self.model.page == Page::Wifi && row_order_changed {
                    self.model.pressed = None;
                }
                self.model.set_wifi(state);
                if first_read && self.model.page == Page::Wifi {
                    self.start_scan();
                }
                self.draw();
            }
            Msg::Bluetooth(state) if self.model.bluetooth.as_ref() != Some(&state) => {
                let first_read = self.model.bluetooth.is_none();
                self.model.bluetooth = Some(state);
                if first_read && self.model.page == Page::Bluetooth {
                    self.start_scan();
                }
                self.draw();
            }
            Msg::Power(state) if self.model.power.as_ref() != Some(&state) => {
                self.model.power = Some(state);
                self.draw();
            }
            Msg::Autostart(state) if self.model.autostart.as_ref() != Some(&state) => {
                self.model.set_autostart(state);
                self.draw();
            }
            Msg::Finished { result, refresh } => self.on_finished(result, refresh),
            Msg::ScanFinished { page, result } => {
                self.model.scanning[page.index()] = false;
                if let Err(error) = result {
                    self.model.set_status(format!("{} scan failed: {error}", page.title()), true);
                }
                self.refresh();
                self.draw();
            }
            Msg::Password { ssid, result } => {
                match result {
                    Ok(password) if self.model.expanded.as_deref() == Some(ssid.as_str()) => self.model.revealed = Some((ssid, password)),
                    Ok(_) => {}
                    Err(text) => self.model.set_status(text, true),
                }
                self.draw();
            }
            Msg::WifiConnected { ssid, result } => self.on_wifi_connected(&ssid, result),
            Msg::Wifi(_) | Msg::Bluetooth(_) | Msg::Power(_) | Msg::Autostart(_) => {}
        }
    }

    fn on_finished(&mut self, result: Result<String, String>, refresh: Page) {
        match result {
            Ok(text) => self.model.set_status(text, false),
            Err(text) => self.model.set_status(text, true),
        }
        if refresh == self.model.page {
            self.refresh();
        }
        self.draw();
    }

    fn on_wifi_connected(&mut self, ssid: &str, result: Result<(String, String), ConnectFailure>) {
        match result {
            Ok((text, details)) => {
                self.model.wifi_connected(ssid);
                self.model.set_status_with_details(text, false, &details);
            }
            Err(error) => {
                self.model.wifi_failed(ssid, error.reason == ConnectError::WrongPassword);
                self.model.set_status_with_details(error.reason.message(ssid), true, &error.details);
            }
        }
        if self.model.page == Page::Wifi {
            self.refresh();
        }
        self.draw();
    }

    fn run_command(&mut self, command: Command) {
        match command {
            Command::WifiPrompt(ssid) => self.model.open_prompt(&ssid),
            Command::WifiConnect(ssid) => self.connect_saved_or_open(&ssid),
            Command::WifiSignIn => {
                self.finish_later(Page::Wifi, "Opened the sign-in page".to_owned(), wifi::open_sign_in_page);
            }
            Command::WifiDisconnect(ssid) => {
                if let Some(network) = self.wifi_network(&ssid).cloned() {
                    self.finish_later(Page::Wifi, format!("Disconnected from {ssid}"), move || wifi::disconnect(&network));
                }
            }
            Command::WifiForget(ssid) => {
                if let Some(network) = self.wifi_network(&ssid).cloned() {
                    self.finish_later(Page::Wifi, format!("Forgot {ssid}"), move || wifi::forget(&network));
                }
            }
            Command::WifiEdit { uuid, name } => {
                self.finish_later(Page::Wifi, format!("Closed settings for {name}"), move || {
                    wifi::edit_profile(&uuid).map_err(|error| format!("Cannot edit {name}: {error}"))
                });
            }
            Command::BluetoothConnect(address) => {
                let name = self.device_name(&address);
                self.model.set_status(format!("Connecting to {name}…"), false);
                self.finish_later(Page::Bluetooth, format!("Connected to {name}"), move || bluetooth::connect(&address));
            }
            Command::BluetoothDisconnect(address) => {
                let name = self.device_name(&address);
                self.finish_later(Page::Bluetooth, format!("Disconnected from {name}"), move || bluetooth::disconnect(&address));
            }
            Command::BluetoothPair(address) => {
                let name = self.device_name(&address);
                self.model.set_status(format!("Pairing with {name}…"), false);
                self.finish_later(Page::Bluetooth, format!("Paired with {name}"), move || bluetooth::pair(&address));
            }
            Command::BluetoothRemove(address) => {
                let name = self.device_name(&address);
                self.finish_later(Page::Bluetooth, format!("Removed {name}"), move || bluetooth::remove(&address));
            }
            Command::AutostartSetEnabled { source, id, name, enabled } => {
                let verb = if enabled { "will start at login" } else { "will no longer start at login" };
                self.finish_later(Page::Autostart, format!("{name} {verb}"), move || autostart::set_enabled(source, &id, enabled));
            }
            Command::UnitStart(unit) => {
                self.model.set_status(format!("Starting {unit}…"), false);
                self.finish_later(Page::Autostart, format!("Started {unit}"), move || autostart::start_unit(&unit));
            }
            Command::UnitStop(unit) => {
                self.finish_later(Page::Autostart, format!("Stopped {unit}"), move || autostart::stop_unit(&unit));
            }
            Command::PowerSetProfile(profile) => {
                self.finish_later(Page::Power, format!("Switched to {}", profile.label()), move || power::set_active_profile(profile));
            }
            Command::PowerSetLidClose { profile, stay_awake } => {
                let action = if stay_awake { "stays awake" } else { "suspends" };
                let message = format!("{}: {action} when lid is closed", profile.label());
                self.finish_later(Page::Power, message, move || power::set_lid_action(profile, stay_awake));
            }
        }
        self.draw();
    }

    fn device_name(&self, address: &str) -> String {
        let devices = self.model.bluetooth.as_ref().map(|state| state.devices.as_slice()).unwrap_or_default();
        devices.iter().find(|device| device.address == address).map_or_else(|| address.to_owned(), |device| device.name.clone())
    }

    fn finish_later(&self, refresh: Page, success: String, work: impl FnOnce() -> Result<(), String> + Send + 'static) {
        self.spawn(move || Msg::Finished { result: work().map(|()| success), refresh });
    }

    fn connect_saved_or_open(&mut self, ssid: &str) {
        if let Some(busy) = &self.model.wifi_connecting {
            return self.model.set_status(format!("Still connecting to {busy}…"), true);
        }
        self.model.wifi_connecting = Some(ssid.to_owned());
        self.connect_wifi(ssid, None);
    }

    /// Caller has set `model.wifi_connecting`; the result always clears it.
    fn connect_wifi(&mut self, ssid: &str, password: Option<String>) {
        let Some(network) = self.wifi_network(ssid).cloned() else {
            self.model.wifi_failed(ssid, false);
            return self.model.set_status(format!("{ssid} is out of range"), true);
        };
        self.model.set_status(format!("Connecting to {ssid}…"), false);
        let ssid = ssid.to_owned();
        self.spawn(move || {
            let result = wifi::connect(&network, password.as_deref()).map(|connection| {
                let mut status = format!("Connected to {ssid}");
                if connection.open_fallback {
                    status.push_str(" without Wi-Fi encryption");
                }
                if let Err(error) = wifi::sign_in_if_blocked() {
                    status.push_str(&format!(". Sign-in page did not open: {error}"));
                }
                (status, connection.details)
            });
            Msg::WifiConnected { ssid, result }
        });
    }

    fn wifi_network(&self, ssid: &str) -> Option<&wifi::Network> {
        self.model.wifi.as_ref()?.networks.iter().find(|network| network.ssid == ssid)
    }

    fn submit_prompt(&mut self) {
        match self.model.submit_prompt() {
            Ok((ssid, password)) => self.connect_wifi(&ssid, Some(password)),
            Err(problem) => self.model.set_status(problem, true),
        }
        self.draw();
    }

    fn toggle_radio(&mut self) {
        let enable = !self.model.radio_enabled();
        match self.model.page {
            Page::Wifi => {
                self.model.wifi = Some(WifiState { enabled: enable, networks: Vec::new() });
                let success = format!("Wi-Fi {}", if enable { "on" } else { "off" });
                self.finish_later(Page::Wifi, success, move || wifi::set_enabled(enable));
            }
            Page::Bluetooth => {
                self.model.bluetooth = Some(BluetoothState { powered: enable, devices: Vec::new() });
                let success = format!("Bluetooth {}", if enable { "on" } else { "off" });
                self.finish_later(Page::Bluetooth, success, move || bluetooth::set_powered(enable));
            }
            Page::Power | Page::Autostart => return,
        }
        self.model.prompt = None;
        self.refresh_soon();
    }

    fn activate(&mut self, hit: Hit) {
        match hit {
            Hit::Page(page) if page != self.model.page => {
                self.model.switch_page(page);
                self.on_page_opened();
            }
            Hit::Page(_) => self.model.logs_open = false,
            Hit::PromptField => {}
            Hit::ToggleLogs => {
                self.model.logs_open = !self.model.logs_open;
                self.model.log_scroll = 0.0;
            }
            Hit::CopyLogs => {
                let log = self.model.logs.iter().map(String::as_str).collect::<Vec<_>>().join("\n\n");
                if self.copy_text(log) {
                    self.model.logs_copied = true;
                }
            }
            Hit::PromptReveal => {
                if let Some(prompt) = self.model.prompt.as_mut() {
                    prompt.show_password = !prompt.show_password;
                }
            }
            Hit::Toggle => self.toggle_radio(),
            Hit::Scan if self.model.page.has_radio() => self.start_scan(),
            Hit::Scan => self.refresh(),
            Hit::RowSwitch(index) => {
                let command = self.model.rows().get(index).and_then(|row| row.switch.as_ref()).map(|switch| switch.command.clone());
                if let Some(command) = command {
                    return self.run_command(command);
                }
            }
            Hit::Row(index) => {
                let primary = self.model.rows().get(index).and_then(|row| row.primary.clone());
                if let Some(command) = primary {
                    return self.run_command(command);
                }
            }
            Hit::Info(index) => {
                let key = self.model.rows().get(index).map(|row| row.key.clone());
                if let Some(key) = key {
                    self.model.toggle_expanded(&key);
                }
            }
            Hit::Reveal(index) => {
                let key = self.model.rows().get(index).map(|row| row.key.clone());
                let Some(ssid) = key else { return };
                if self.model.revealed_for(&ssid).is_some() {
                    self.model.revealed = None;
                } else if let Some(network) = self.wifi_network(&ssid).cloned() {
                    self.spawn(move || Msg::Password { result: wifi::read_password(&network), ssid });
                }
            }
            Hit::Copy(index) => self.copy_password(index),
            Hit::Button(row, button) => {
                let command = self.model.rows().get(row).and_then(|row| row.buttons.get(button)).map(|b| b.command.clone());
                if let Some(command) = command {
                    return self.run_command(command);
                }
            }
            Hit::PromptConnect => return self.submit_prompt(),
            Hit::PromptCancel => self.model.prompt = None,
        }
        self.draw();
    }

    fn pointer_moved(&mut self, x: f32, y: f32) {
        let (_, layout) = self.layout();
        let hover = layout.hit_test(x, y);
        if hover == self.model.hover {
            return;
        }
        self.model.hover = hover;
        self.draw();
    }

    fn pointer_pressed(&mut self, x: f32, y: f32) {
        let (_, layout) = self.layout();
        self.model.pressed = layout.hit_test(x, y);
        self.draw();
    }

    fn pointer_released(&mut self, x: f32, y: f32) {
        let (_, layout) = self.layout();
        let hit = layout.hit_test(x, y);
        let pressed = self.model.pressed.take();
        match hit.filter(|hit| Some(*hit) == pressed) {
            Some(hit) => self.activate(hit),
            None => self.draw(),
        }
    }

    fn copy_password(&mut self, index: usize) {
        let key = self.model.rows().get(index).map(|row| row.key.clone());
        let text = key.and_then(|key| self.model.revealed_for(&key).map(str::to_owned));
        if let Some(text) = text {
            if self.copy_text(text) {
                self.model.set_status("Password copied to clipboard", false);
            }
        }
    }

    fn copy_text(&mut self, text: String) -> bool {
        let (Some(manager), Some(device)) = (&self.data_device_manager, &self.data_device) else {
            self.model.set_status("Clipboard unavailable", true);
            return false;
        };
        let source = manager.create_copy_paste_source(&self.qh, CLIPBOARD_MIME_TYPES);
        source.set_selection(device, self.last_serial);
        self.clipboard = Some(Clipboard { source, text });
        true
    }

    fn scroll(&mut self, pixels: f32) {
        self.last_scroll = Some(Instant::now());
        let (_, layout) = self.layout();
        let offset = self.model.scroll_offset();
        let target = (*offset + pixels).clamp(0.0, layout.max_scroll);
        if target == *offset {
            return;
        }
        *offset = target;
        self.draw();
    }

    fn on_key(&mut self, event: KeyEvent) {
        if self.model.logs_open {
            match event.keysym {
                Keysym::Escape => {
                    self.model.logs_open = false;
                    self.draw();
                }
                Keysym::Up => self.scroll(-ui::LOG_LINE_HEIGHT),
                Keysym::Down => self.scroll(ui::LOG_LINE_HEIGHT),
                Keysym::Page_Up => self.scroll(-(self.surface.size.1 as f32) / 2.0),
                Keysym::Page_Down => self.scroll(self.surface.size.1 as f32 / 2.0),
                _ => {}
            }
            return;
        }
        if self.model.prompt.is_none() {
            if event.keysym == Keysym::Escape {
                self.exit = true;
            }
            return;
        }
        match event.keysym {
            // Closing only hides the prompt; a running attempt still reports its result.
            Keysym::Escape => self.model.prompt = None,
            Keysym::Return | Keysym::KP_Enter => return self.submit_prompt(),
            keysym => {
                let Some(prompt) = self.model.editable_prompt() else { return };
                match (keysym, event.utf8) {
                    (Keysym::BackSpace, _) => prompt.backspace(),
                    (_, Some(text)) => prompt.insert(&text),
                    (_, None) => return,
                }
            }
        }
        self.draw();
    }
}

impl CompositorHandler for App {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, factor: i32) {
        if factor == self.scale {
            return;
        }
        self.scale = factor;
        self.icons.clear();
        self.resize(self.surface.size);
        self.draw();
    }
    fn transform_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: wl_output::Transform) {}
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {
        self.frame_pending = false;
        if self.redraw_queued {
            self.paint_frame();
        }
    }
    fn surface_enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
    fn surface_leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
}

impl WindowHandler for App {
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Window) {
        self.exit = true;
    }

    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &Window, configure: WindowConfigure, _: u32) {
        let pick = |suggested: Option<NonZeroU32>, current: u32| suggested.map_or(current, NonZeroU32::get);
        let size = (pick(configure.new_size.0, self.surface.size.0), pick(configure.new_size.1, self.surface.size.1));
        if size != self.surface.size || !self.surface.configured {
            self.resize(size);
        }
        self.surface.configured = true;
        self.draw();
    }
}

impl SeatHandler for App {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
    fn new_capability(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat, capability: Capability) {
        if capability == Capability::Keyboard && self.keyboard.is_none() {
            let repeat = Box::new(|app: &mut App, _: &wl_keyboard::WlKeyboard, event: KeyEvent| app.on_key(event));
            self.keyboard = self.seat_state.get_keyboard_with_repeat(qh, &seat, None, self.loop_handle.clone(), repeat).ok();
        }
        if self.data_device.is_none() {
            self.data_device = self.data_device_manager.as_ref().map(|manager| manager.get_data_device(qh, &seat));
        }
        if capability == Capability::Pointer && self.pointer.is_none() {
            let cursor_surface = self.compositor.create_surface(qh);
            self.pointer = self.seat_state.get_pointer_with_theme(qh, &seat, self.shm.wl_shm(), cursor_surface, ThemeSpec::System).ok();
        }
    }
    fn remove_capability(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat, capability: Capability) {
        match capability {
            Capability::Keyboard => self.keyboard = None,
            Capability::Pointer => self.pointer = None,
            _ => {}
        }
    }
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl KeyboardHandler for App {
    fn enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: &wl_surface::WlSurface, _: u32, _: &[u32], _: &[Keysym]) {}
    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: &wl_surface::WlSurface, _: u32) {}
    fn press_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, event: KeyEvent) {
        self.on_key(event);
    }
    fn release_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, _: KeyEvent) {}
    fn update_modifiers(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, _: Modifiers, _: RawModifiers, _: u32) {}
    fn repeat_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, _: KeyEvent) {}
}

impl PointerHandler for App {
    fn pointer_frame(&mut self, connection: &Connection, _: &QueueHandle<Self>, _: &wl_pointer::WlPointer, events: &[PointerEvent]) {
        let mut scroll_pixels = 0.0;
        for event in events {
            let (x, y) = (event.position.0 as f32, event.position.1 as f32);
            match event.kind {
                PointerEventKind::Enter { .. } => {
                    if let Some(pointer) = &self.pointer {
                        let _ = pointer.set_cursor(connection, CursorIcon::Default);
                    }
                    self.pointer_moved(x, y);
                }
                PointerEventKind::Leave { .. } => {
                    self.model.hover = None;
                    self.draw();
                }
                PointerEventKind::Motion { .. } => self.pointer_moved(x, y),
                PointerEventKind::Press { button: BTN_LEFT, serial, .. } => {
                    self.last_serial = serial;
                    self.pointer_pressed(x, y);
                }
                PointerEventKind::Release { button: BTN_LEFT, .. } => self.pointer_released(x, y),
                PointerEventKind::Axis { vertical, .. } => {
                    let notch = ROW_HEIGHT * SCROLL_NOTCH_ROWS;
                    let pixels = if vertical.discrete != 0 { vertical.discrete as f32 * notch } else { vertical.absolute as f32 };
                    scroll_pixels += pixels;
                }
                _ => {}
            }
        }
        if scroll_pixels != 0.0 {
            self.scroll(scroll_pixels);
        }
    }
}

impl OutputHandler for App {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }
    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
}

impl ShmHandler for App {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for App {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState, SeatState];
}

delegate_compositor!(App);
delegate_output!(App);
delegate_shm!(App);
delegate_seat!(App);
delegate_keyboard!(App);
delegate_pointer!(App);
delegate_xdg_shell!(App);
delegate_xdg_window!(App);
delegate_registry!(App);
delegate_data_device!(App);

impl DataDeviceHandler for App {
    fn enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice, _: f64, _: f64, _: &wl_surface::WlSurface) {}
    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {}
    fn motion(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice, _: f64, _: f64) {}
    fn selection(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {}
    fn drop_performed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {}
}

impl DataOfferHandler for App {
    fn source_actions(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &mut DragOffer, _: DndAction) {}
    fn selected_action(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &mut DragOffer, _: DndAction) {}
}

impl DataSourceHandler for App {
    fn accept_mime(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource, _: Option<String>) {}
    fn send_request(&mut self, _: &Connection, _: &QueueHandle<Self>, source: &WlDataSource, _: String, mut fd: WritePipe) {
        if let Some(clipboard) = self.clipboard.as_ref().filter(|clipboard| clipboard.source.inner() == source) {
            let text = clipboard.text.clone();
            thread::spawn(move || {
                let _ = fd.write_all(text.as_bytes());
            });
        }
    }
    /// Another client took the clipboard: drop our copy of the secret.
    fn cancelled(&mut self, _: &Connection, _: &QueueHandle<Self>, source: &WlDataSource) {
        if self.clipboard.as_ref().is_some_and(|clipboard| clipboard.source.inner() == source) {
            self.clipboard = None;
        }
    }
    fn dnd_dropped(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {}
    fn dnd_finished(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {}
    fn action(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource, _: DndAction) {}
}
