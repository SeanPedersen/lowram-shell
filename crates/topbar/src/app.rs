//! Wayland side: the top-anchored bar surface (reserves space), the calendar popup surface, pointer
//! input and the event sources. Everything is reactive: an inotify watch for the custom text and a
//! timer aligned to the minute for the clock; the process sleeps otherwise.

use crate::calendar::{self, Month};
use crate::calendar_ui::{self, Hit};
use crate::theme::*;
use crate::ui::{self, Content, Layout, Painter, Target};
use crate::menu_ui::{self, MenuLayout};
use crate::tray::{self, IconSource, MenuEntry, TrayCommand, TrayEvent, TrayItem};
use crate::system_bus::{self, SystemEvent};
use crate::{bartext, clock, launch, power_inhibit, status, watch};
use futures_channel::mpsc::UnboundedSender;
use gfx::{AppIcons, Fonts, Icons, Pixmap};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    delegate_compositor, delegate_layer, delegate_output, delegate_pointer, delegate_registry, delegate_seat,
    delegate_shm,
    output::{OutputHandler, OutputState},
    reexports::{
        calloop::{
            EventLoop, Interest, Mode, PostAction,
            channel::{self, Event as ChannelEvent},
            generic::Generic,
            timer::{TimeoutAction, Timer},
        },
        calloop_wayland_source::WaylandSource,
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        Capability, SeatHandler, SeatState,
        pointer::{BTN_LEFT, BTN_RIGHT, CursorIcon, PointerEvent, PointerEventKind, PointerHandler, ThemeSpec, ThemedPointer},
    },
    shell::{
        WaylandSurface,
        wlr_layer::{Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface, LayerSurfaceConfigure},
    },
    shm::{Shm, ShmHandler, slot::SlotPool},
};
use std::os::fd::AsRawFd;
use std::path::PathBuf;
use std::time::Duration;
use wayland_client::{
    Connection, QueueHandle,
    globals::{GlobalList, registry_queue_init},
    protocol::{wl_output, wl_pointer, wl_seat, wl_shm, wl_surface},
};

const BYTES_PER_PIXEL: usize = 4;
const STARTUP_ROUNDTRIPS: usize = 3;
const SYMBOLIC_SUFFIX: &str = "-symbolic";

struct Surface {
    layer: LayerSurface,
    pool: SlotPool,
    pixmap: Option<Pixmap>,
}

impl Surface {
    fn new(layer: LayerSurface, shm: &Shm) -> Result<Self, String> {
        let pool = SlotPool::new(BYTES_PER_PIXEL, shm).map_err(|e| e.to_string())?;
        Ok(Self { layer, pool, pixmap: None })
    }

    fn owns(&self, surface: &wl_surface::WlSurface) -> bool {
        self.layer.wl_surface() == surface
    }

    fn reallocate(&mut self, logical: (u32, u32), scale: i32) {
        self.pixmap = Pixmap::new((logical.0 * scale as u32).max(1), (logical.1 * scale as u32).max(1));
    }

    fn present(&mut self, scale: i32) {
        let Some(pixmap) = self.pixmap.as_ref() else { return };
        let (width, height) = (pixmap.width() as i32, pixmap.height() as i32);
        let Ok((buffer, canvas)) = self.pool.create_buffer(width, height, width * 4, wl_shm::Format::Argb8888) else {
            return;
        };
        for (dst, src) in canvas.chunks_exact_mut(4).zip(pixmap.data().chunks_exact(4)) {
            dst.copy_from_slice(&[src[2], src[1], src[0], src[3]]);
        }
        let surface = self.layer.wl_surface();
        surface.set_buffer_scale(scale);
        surface.damage_buffer(0, 0, width, height);
        let _ = buffer.attach_to(surface);
        self.layer.commit();
    }
}

enum PopupKind {
    Calendar,
    Menu { key: String, entries: Vec<MenuEntry>, layout: MenuLayout, hover: Option<usize> },
}

struct Popup {
    surface: Surface,
    kind: PopupKind,
}

struct App {
    registry_state: RegistryState,
    seat_state: SeatState,
    output_state: OutputState,
    compositor: CompositorState,
    shm: Shm,
    layer_shell: LayerShell,
    qh: QueueHandle<App>,
    loop_handle: smithay_client_toolkit::reexports::calloop::LoopHandle<'static, App>,
    fonts: Fonts,
    icons: Icons,
    pointer: Option<ThemedPointer>,
    bar: Surface,
    bar_width: u32,
    popup: Option<Popup>,
    shown_month: Month,
    tray_items: Vec<TrayItem>,
    tray_icons: Vec<Option<Pixmap>>,
    app_icons: AppIcons,
    tray_commands: UnboundedSender<TrayCommand>,
    pending_menu_anchor: f32,
    scale: i32,
    text: String,
    clock: clock::ClockText,
    status: status::Status,
    hover: Option<Target>,
    pressed: Option<(Target, u32)>,
    pressed_popup: Option<usize>,
    pressed_calendar: Option<Hit>,
    close_generation: u64,
}

pub fn run() -> Result<(), String> {
    clock::init_locale();
    let connection = Connection::connect_to_env().map_err(|e| e.to_string())?;
    let (globals, mut event_queue) = registry_queue_init(&connection).map_err(|e| e.to_string())?;
    let qh = event_queue.handle();
    let mut event_loop: EventLoop<App> = EventLoop::try_new().map_err(|e| e.to_string())?;
    let (tray_events, tray_receiver) = channel::channel::<TrayEvent>();
    let tray_commands = tray::spawn(tray_events);
    let (system_events, system_receiver) = channel::channel::<SystemEvent>();
    let config_notify = system_bus::spawn(system_events);
    let mut app = App::new(&globals, &qh, event_loop.handle(), tray_commands)?;
    insert_clock_timer(&event_loop)?;
    insert_text_watch(&event_loop)?;
    insert_power_watch(&event_loop, config_notify);
    event_loop
        .handle()
        .insert_source(tray_receiver, |event, _, app| {
            if let ChannelEvent::Msg(event) = event {
                app.on_tray_event(event);
            }
        })
        .map_err(|e| e.to_string())?;
    event_loop
        .handle()
        .insert_source(system_receiver, |event, _, app| {
            if let ChannelEvent::Msg(event) = event {
                app.on_system_event(event);
            }
        })
        .map_err(|e| e.to_string())?;
    for _ in 0..STARTUP_ROUNDTRIPS {
        event_queue.roundtrip(&mut app).map_err(|e| e.to_string())?;
    }
    WaylandSource::new(connection, event_queue).insert(event_loop.handle()).map_err(|e| e.to_string())?;
    loop {
        event_loop.dispatch(None, &mut app).map_err(|e| e.to_string())?;
    }
}

fn insert_clock_timer(event_loop: &EventLoop<App>) -> Result<(), String> {
    let timer = Timer::from_duration(clock::until_next_minute());
    event_loop
        .handle()
        .insert_source(timer, |_, _, app| {
            app.refresh_clock();
            TimeoutAction::ToDuration(clock::until_next_minute())
        })
        .map(drop)
        .map_err(|e| e.to_string())
}

fn insert_text_watch(event_loop: &EventLoop<App>) -> Result<(), String> {
    let path = bartext::path().ok_or("HOME is not set")?;
    let fd = watch::watch_writes(&path).ok_or("cannot watch the bartext file")?;
    let raw_fd = fd.as_raw_fd();
    event_loop
        .handle()
        .insert_source(Generic::new(fd, Interest::READ, Mode::Level), move |_, _, app| {
            watch::drain(raw_fd);
            app.refresh_text();
            Ok(PostAction::Continue)
        })
        .map(drop)
        .map_err(|e| e.to_string())
}

fn insert_power_watch(event_loop: &EventLoop<App>, notify: UnboundedSender<()>) {
    let Some(dir) = power_inhibit::config_dir() else { return };
    let Some(fd) = watch::watch_dir_writes(&dir) else { return };
    let raw_fd = fd.as_raw_fd();
    let _ = event_loop.handle().insert_source(Generic::new(fd, Interest::READ, Mode::Level), move |_, _, _| {
        watch::drain(raw_fd);
        let _ = notify.unbounded_send(());
        Ok(PostAction::Continue)
    });
}

/// Candidate files for an item that ships its own icon directory.
fn themed_icon_path(source: &IconSource) -> Option<PathBuf> {
    if source.theme_path.is_empty() || source.name.is_empty() {
        return None;
    }
    ["png", "svg"]
        .iter()
        .map(|extension| PathBuf::from(&source.theme_path).join(format!("{}.{extension}", source.name)))
        .find(|path| path.is_file())
}

impl App {
    fn new(
        globals: &GlobalList,
        qh: &QueueHandle<App>,
        loop_handle: smithay_client_toolkit::reexports::calloop::LoopHandle<'static, App>,
        tray_commands: UnboundedSender<TrayCommand>,
    ) -> Result<Self, String> {
        let compositor = CompositorState::bind(globals, qh).map_err(|e| e.to_string())?;
        let layer_shell = LayerShell::bind(globals, qh).map_err(|_| "compositor lacks wlr-layer-shell".to_owned())?;
        let shm = Shm::bind(globals, qh).map_err(|e| e.to_string())?;
        let layer = layer_shell.create_layer_surface(qh, compositor.create_surface(qh), Layer::Top, Some("topbar"), None);
        layer.set_anchor(Anchor::TOP | Anchor::LEFT | Anchor::RIGHT);
        layer.set_exclusive_zone(BAR_HEIGHT as i32);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        layer.set_size(0, BAR_HEIGHT);
        layer.commit();
        let shown_month = calendar::today().map_or(Month { year: 1970, month: 1 }, |today| today.month);
        Ok(Self {
            registry_state: RegistryState::new(globals),
            seat_state: SeatState::new(globals, qh),
            output_state: OutputState::new(globals, qh),
            bar: Surface::new(layer, &shm)?,
            compositor,
            shm,
            layer_shell,
            qh: qh.clone(),
            loop_handle,
            fonts: Fonts::load(FONT_FAMILY).ok_or("cannot load font")?,
            icons: Icons::new(ICON_DIRS.iter().map(PathBuf::from).collect()),
            pointer: None,
            bar_width: 0,
            popup: None,
            shown_month,
            tray_items: Vec::new(),
            tray_icons: Vec::new(),
            app_icons: AppIcons::new(),
            tray_commands,
            pending_menu_anchor: 0.0,
            scale: 1,
            text: bartext::read(),
            clock: clock::now(),
            status: status::read(),
            hover: None,
            pressed: None,
            pressed_popup: None,
            pressed_calendar: None,
            close_generation: 0,
        })
    }

    fn layout(&self) -> Layout {
        ui::layout(self.bar_width as f32, &self.fonts, &self.clock, &self.status, self.tray_items.len())
    }

    fn refresh_text(&mut self) {
        let text = bartext::read();
        if text == self.text {
            return;
        }
        self.text = text;
        self.draw_bar();
    }

    fn refresh_clock(&mut self) {
        let clock = clock::now();
        let status = status::Status { bluetooth: self.status.bluetooth, ..status::read() };
        if clock == self.clock && status == self.status {
            return;
        }
        self.clock = clock;
        self.status = status;
        self.draw_bar();
        self.draw_popup();
    }

    fn on_system_event(&mut self, event: SystemEvent) {
        match event {
            SystemEvent::WifiChanged => {
                let wifi = status::read_wifi();
                if wifi == self.status.wifi {
                    return;
                }
                self.status.wifi = wifi;
                self.draw_bar();
            }
            SystemEvent::BatteryChanged => {
                let battery = status::read_battery();
                if battery == self.status.battery {
                    return;
                }
                self.status.battery = battery;
                self.draw_bar();
            }
            SystemEvent::Bluetooth(bluetooth) => {
                if bluetooth == self.status.bluetooth {
                    return;
                }
                self.status.bluetooth = bluetooth;
                self.draw_bar();
            }
        }
    }

    fn resize_bar(&mut self, logical_width: u32) {
        self.bar_width = logical_width;
        self.bar.reallocate((logical_width, BAR_HEIGHT), self.scale);
        self.draw_bar();
    }

    fn draw_bar(&mut self) {
        if self.bar_width == 0 {
            return;
        }
        let layout = self.layout();
        let scale = self.scale;
        let Some(pixmap) = self.bar.pixmap.as_mut() else { return };
        let content = Content { text: &self.text, clock: &self.clock, status: &self.status, tray: &self.tray_icons };
        let mut painter = Painter { pixmap, fonts: &self.fonts, icons: &mut self.icons, scale: scale as f32 };
        ui::paint(&mut painter, &layout, &content, self.hover);
        self.bar.present(scale);
    }

    fn draw_popup(&mut self) {
        let (scale, month) = (self.scale, self.shown_month);
        let Some(popup) = self.popup.as_mut() else { return };
        let Some(pixmap) = popup.surface.pixmap.as_mut() else { return };
        let mut painter = Painter { pixmap, fonts: &self.fonts, icons: &mut self.icons, scale: scale as f32 };
        match &popup.kind {
            PopupKind::Calendar => calendar_ui::paint(&mut painter, month, calendar::today().as_ref()),
            PopupKind::Menu { entries, layout, hover, .. } => menu_ui::paint(&mut painter, layout, entries, *hover),
        }
        popup.surface.present(scale);
    }

    /// Creates the popup surface; `left_margin` positions it from the screen's left edge, `None` centers it.
    fn open_popup(&mut self, kind: PopupKind, size: (u32, u32), left_margin: Option<i32>) {
        let layer = self.layer_shell.create_layer_surface(
            &self.qh,
            self.compositor.create_surface(&self.qh),
            Layer::Top,
            Some("topbar-popup"),
            None,
        );
        layer.set_anchor(if left_margin.is_some() { Anchor::TOP | Anchor::LEFT } else { Anchor::TOP });
        layer.set_margin(POPUP_MARGIN_TOP, 0, 0, left_margin.unwrap_or(0));
        layer.set_exclusive_zone(0);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        layer.set_size(size.0, size.1);
        layer.commit();
        let Ok(mut surface) = Surface::new(layer, &self.shm) else { return };
        surface.reallocate(size, self.scale);
        self.popup = Some(Popup { surface, kind });
    }

    fn toggle_calendar(&mut self) {
        let was_calendar = matches!(self.popup.take(), Some(Popup { kind: PopupKind::Calendar, .. }));
        if was_calendar {
            return;
        }
        self.shown_month = calendar::today().map_or(self.shown_month, |today| today.month);
        self.open_popup(PopupKind::Calendar, calendar_ui::size(), None);
    }

    fn open_menu(&mut self, key: String, entries: Vec<MenuEntry>) {
        let layout = menu_ui::layout(&self.fonts, &entries);
        let size = layout.size;
        let max_left = (self.bar_width as f32 - size.0 as f32 - MENU_EDGE_MARGIN).max(MENU_EDGE_MARGIN);
        let left = (self.pending_menu_anchor - size.0 as f32 / 2.0).clamp(MENU_EDGE_MARGIN, max_left);
        self.open_popup(PopupKind::Menu { key, entries, layout, hover: None }, size, Some(left as i32));
    }

    fn schedule_popup_close(&mut self) {
        if self.popup.is_none() {
            return;
        }
        self.close_generation += 1;
        let generation = self.close_generation;
        let timer = Timer::from_duration(Duration::from_millis(POPUP_CLOSE_GRACE_MS));
        let _ = self.loop_handle.insert_source(timer, move |_, _, app| {
            if app.close_generation == generation {
                app.popup = None;
            }
            TimeoutAction::Drop
        });
    }

    fn cancel_popup_close(&mut self) {
        self.close_generation += 1;
    }

    fn set_hover(&mut self, hover: Option<Target>) {
        if hover != self.hover {
            self.hover = hover;
            self.draw_bar();
        }
    }

    fn send(&self, command: TrayCommand) {
        let _ = self.tray_commands.unbounded_send(command);
    }

    fn render_tray_icon(&mut self, source: &IconSource) -> Option<Pixmap> {
        let icon_px = TRAY_ICON_SIZE * self.scale as u32;
        if let Some(path) = themed_icon_path(source) {
            if let Some(icon) = gfx::icons::load_image(&path, icon_px) {
                return Some(icon);
            }
        }
        if !source.name.is_empty() {
            self.app_icons.ensure(&source.name, icon_px);
            if let Some(icon) = self.app_icons.get(&source.name, icon_px) {
                let mut icon = icon.clone();
                if source.name.ends_with(SYMBOLIC_SUFFIX) {
                    gfx::icons::tint(&mut icon, foreground());
                }
                return Some(icon);
            }
        }
        let (width, height, bytes) = source.pixmap.as_ref()?;
        gfx::icons::from_argb_bytes(*width, *height, bytes, icon_px)
    }

    fn on_tray_event(&mut self, event: TrayEvent) {
        match event {
            TrayEvent::Upsert(item) => {
                if !self.tray_items.iter().any(|existing| existing.key == item.key) {
                    self.app_icons.revalidate();
                }
                let icon = self.render_tray_icon(&item.icon);
                match self.tray_items.iter().position(|existing| existing.key == item.key) {
                    Some(index) => {
                        self.tray_items[index] = item;
                        self.tray_icons[index] = icon;
                    }
                    None => {
                        self.tray_items.push(item);
                        self.tray_icons.push(icon);
                    }
                }
                self.draw_bar();
            }
            TrayEvent::Remove(key) => {
                let Some(index) = self.tray_items.iter().position(|item| item.key == key) else { return };
                self.tray_items.remove(index);
                self.tray_icons.remove(index);
                self.hover = None;
                self.draw_bar();
            }
            TrayEvent::Menu { key, entries } => self.open_menu(key, entries),
        }
    }

    fn activate(&mut self, target: Target, button: u32) {
        match (target, button) {
            (Target::Power, BTN_LEFT) => launch::launch(&launch::sibling_binary(POWER_MENU_COMMAND)),
            (Target::Clock, BTN_LEFT) => self.toggle_calendar(),
            (Target::Tray(index), button) => self.activate_tray(index, button),
            _ => {}
        }
    }

    fn activate_tray(&mut self, index: usize, button: u32) {
        let Some(item) = self.tray_items.get(index) else { return };
        let Some(slot) = self.layout().tray.get(index).copied() else { return };
        let key = item.key.clone();
        let (x, y) = (slot.center_x() as i32, BAR_HEIGHT as i32);
        let wants_menu = button == BTN_RIGHT;
        match (wants_menu, item.has_menu) {
            (true, true) => {
                self.pending_menu_anchor = slot.center_x();
                self.popup = None;
                self.send(TrayCommand::FetchMenu { key });
            }
            (true, false) => self.send(TrayCommand::ContextMenu { key, x, y }),
            (false, _) if item.activate_is_noop => {
                if let Some(command) = launch::desktop_launch_command(&item.app_id) {
                    launch::launch(&command);
                }
            }
            (false, _) => self.send(TrayCommand::Activate { key, x, y }),
        }
    }

    fn calendar_clicked(&mut self, hit: Hit) {
        self.shown_month = match hit {
            Hit::Previous => self.shown_month.shifted(-1),
            Hit::Next => self.shown_month.shifted(1),
            Hit::Title => calendar::today().map_or(self.shown_month, |today| today.month),
        };
        self.draw_popup();
    }

    fn bar_pointer(&mut self, connection: &Connection, event: &PointerEvent) {
        let target = self.layout().hit_test(event.position.0 as f32, event.position.1 as f32);
        match event.kind {
            PointerEventKind::Enter { .. } => {
                self.cancel_popup_close();
                self.set_default_cursor(connection);
                self.set_hover(target);
            }
            PointerEventKind::Motion { .. } => self.set_hover(target),
            PointerEventKind::Leave { .. } => {
                self.pressed = None;
                self.set_hover(None);
                self.schedule_popup_close();
            }
            PointerEventKind::Press { button, .. } => self.pressed = target.map(|target| (target, button)),
            PointerEventKind::Release { button, .. } => {
                let pressed = self.pressed.take();
                if let Some(target) = target.filter(|target| pressed == Some((*target, button))) {
                    self.activate(target, button);
                }
            }
            _ => {}
        }
    }

    fn popup_pointer(&mut self, connection: &Connection, event: &PointerEvent) {
        let (x, y) = (event.position.0 as f32, event.position.1 as f32);
        match event.kind {
            PointerEventKind::Enter { .. } => {
                self.cancel_popup_close();
                self.set_default_cursor(connection);
            }
            PointerEventKind::Leave { .. } => {
                self.pressed_calendar = None;
                self.pressed_popup = None;
                self.schedule_popup_close();
            }
            _ => {}
        }
        let is_calendar = matches!(self.popup.as_ref().map(|popup| &popup.kind), Some(PopupKind::Calendar));
        if is_calendar {
            self.calendar_pointer(event, calendar_ui::hit_test(x, y));
        } else {
            self.menu_pointer(event, x, y);
        }
    }

    fn calendar_pointer(&mut self, event: &PointerEvent, hit: Option<Hit>) {
        match event.kind {
            PointerEventKind::Press { button: BTN_LEFT, .. } => self.pressed_calendar = hit,
            PointerEventKind::Release { button: BTN_LEFT, .. } => {
                let pressed = self.pressed_calendar.take();
                if let Some(hit) = hit.filter(|hit| Some(*hit) == pressed) {
                    self.calendar_clicked(hit);
                }
            }
            _ => {}
        }
    }

    fn menu_pointer(&mut self, event: &PointerEvent, x: f32, y: f32) {
        let Some(Popup { kind: PopupKind::Menu { key, entries, layout, hover }, .. }) = self.popup.as_mut() else { return };
        let row = menu_ui::hit_test(layout, entries, x, y);
        match event.kind {
            PointerEventKind::Motion { .. } | PointerEventKind::Enter { .. } if *hover != row => {
                *hover = row;
                self.draw_popup();
            }
            PointerEventKind::Press { button: BTN_LEFT, .. } => self.pressed_popup = row,
            PointerEventKind::Release { button: BTN_LEFT, .. } => {
                let pressed = self.pressed_popup.take();
                let Some(index) = row.filter(|row| Some(*row) == pressed) else { return };
                let command = TrayCommand::MenuClick { key: key.clone(), id: entries[index].id };
                self.popup = None;
                self.send(command);
            }
            _ => {}
        }
    }

    fn rerender_tray_icons(&mut self) {
        let sources: Vec<IconSource> = self.tray_items.iter().map(|item| item.icon.clone()).collect();
        self.tray_icons = sources.iter().map(|source| self.render_tray_icon(source)).collect();
        self.draw_bar();
    }

    fn set_default_cursor(&self, connection: &Connection) {
        if let Some(pointer) = &self.pointer {
            let _ = pointer.set_cursor(connection, CursorIcon::Default);
        }
    }
}

impl CompositorHandler for App {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, factor: i32) {
        if factor == self.scale {
            return;
        }
        self.scale = factor;
        self.resize_bar(self.bar_width);
        self.popup = None;
        self.rerender_tray_icons();
    }
    fn transform_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: wl_output::Transform) {}
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {}
    fn surface_enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
    fn surface_leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
}

impl LayerShellHandler for App {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        if self.bar.owns(layer.wl_surface()) {
            std::process::exit(0);
        }
        self.popup = None;
    }

    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface, configure: LayerSurfaceConfigure, _: u32) {
        if self.popup.as_ref().is_some_and(|popup| popup.surface.owns(layer.wl_surface())) {
            self.draw_popup();
            return;
        }
        let width = configure.new_size.0;
        if width == 0 || width == self.bar_width && self.bar.pixmap.is_some() {
            self.draw_bar();
            return;
        }
        self.resize_bar(width);
    }
}

impl SeatHandler for App {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
    fn new_capability(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat, capability: Capability) {
        if capability != Capability::Pointer || self.pointer.is_some() {
            return;
        }
        let cursor_surface = self.compositor.create_surface(qh);
        self.pointer = self
            .seat_state
            .get_pointer_with_theme(qh, &seat, self.shm.wl_shm(), cursor_surface, ThemeSpec::System)
            .ok();
    }
    fn remove_capability(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat, capability: Capability) {
        if capability == Capability::Pointer {
            self.pointer = None;
        }
    }
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl PointerHandler for App {
    fn pointer_frame(&mut self, connection: &Connection, _: &QueueHandle<Self>, _: &wl_pointer::WlPointer, events: &[PointerEvent]) {
        for event in events {
            if self.bar.owns(&event.surface) {
                self.bar_pointer(connection, event);
            } else if self.popup.as_ref().is_some_and(|popup| popup.surface.owns(&event.surface)) {
                self.popup_pointer(connection, event);
            }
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
delegate_pointer!(App);
delegate_layer!(App);
delegate_registry!(App);
