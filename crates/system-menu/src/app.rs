//! Wayland side: layer-shell surface, input, shm buffers and the calloop event loop.
//! The surface and its buffers exist only while the popover is visible.

use crate::backends::{self, Snapshot};
use crate::ipc::{self, Command};
use crate::osd;
use crate::render;
use crate::theme::{OSD_BOTTOM_MARGIN, RIGHT_MARGIN, TOP_MARGIN};
use crate::ui::{self, Hit, Model, Painter};
use gfx::{Fonts, Icons, Pixmap};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState, Region},
    delegate_compositor, delegate_keyboard, delegate_layer, delegate_output, delegate_pointer,
    delegate_registry, delegate_seat, delegate_shm,
    output::{OutputHandler, OutputState},
    reexports::{
        calloop::{
            EventLoop, Interest, LoopHandle, Mode, PostAction,
            channel::{self, Event as ChannelEvent, Sender},
            generic::Generic,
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
        wlr_layer::{Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface, LayerSurfaceConfigure},
    },
    shm::{Shm, ShmHandler, slot::SlotPool},
};
use std::thread;
use std::time::{Duration, Instant};
use wayland_client::{
    Connection, QueueHandle,
    globals::registry_queue_init,
    protocol::{wl_keyboard, wl_output, wl_pointer, wl_seat, wl_shm, wl_surface},
};

/// Focus changes right after opening (e.g. a dropdown terminal hiding itself) must not dismiss the menu.
const FOCUS_LOSS_GRACE: Duration = Duration::from_millis(400);
const REFRESH_DELAY: Duration = Duration::from_millis(500);
const VOLUME_POLL_INTERVAL: Duration = Duration::from_millis(300);
const SNAPSHOT_POLL_INTERVAL: Duration = Duration::from_secs(2);
const OSD_HIDE_DELAY: Duration = Duration::from_millis(1500);
const BYTES_PER_PIXEL: usize = 4;
const POOL_BUFFER_COUNT: usize = 2;

#[derive(Clone, Copy)]
pub enum StartMode {
    Visible,
    Hidden,
}

enum Msg {
    Command(Command),
    Osd(backends::Volume),
    Snapshot(Snapshot),
    Volume(backends::Volume),
}

struct Window {
    layer: LayerSurface,
    pool: SlotPool,
    pixmap: Pixmap,
    configured: bool,
    had_keyboard_focus: bool,
    shown_at: Instant,
}

/// Transparent fullscreen surface below the menu: a click on it (= outside the menu) dismisses the menu.
struct Backdrop {
    layer: LayerSurface,
    pool: Option<SlotPool>,
}

struct App {
    registry_state: RegistryState,
    seat_state: SeatState,
    output_state: OutputState,
    compositor: CompositorState,
    shm: Shm,
    layer_shell: LayerShell,
    connection: Connection,
    qh: QueueHandle<App>,
    loop_handle: LoopHandle<'static, App>,
    messages: Sender<Msg>,
    fonts: Fonts,
    icons: Icons,
    model: Model,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    pointer: Option<ThemedPointer>,
    window: Option<Window>,
    backdrop: Option<Backdrop>,
    scale: i32,
    visibility_generation: u64,
    osd: Option<Window>,
    osd_volume: backends::Volume,
    osd_generation: u64,
}

pub fn run(mode: StartMode) -> Result<(), String> {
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
    let listener = ipc::bind().map_err(|e| e.to_string())?;
    let command_sender = messages.clone();
    loop_handle
        .insert_source(Generic::new(listener, Interest::READ, Mode::Level), move |_, listener, _| {
            while let Ok((stream, _)) = listener.accept() {
                if let Some(command) = ipc::receive(stream) {
                    let _ = command_sender.send(Msg::Command(command));
                }
            }
            Ok(PostAction::Continue)
        })
        .map_err(|e| e.to_string())?;

    let mut app = App {
        registry_state: RegistryState::new(&globals),
        seat_state: SeatState::new(&globals, &qh),
        output_state: OutputState::new(&globals, &qh),
        compositor: CompositorState::bind(&globals, &qh).map_err(|e| e.to_string())?,
        shm: Shm::bind(&globals, &qh).map_err(|e| e.to_string())?,
        layer_shell: LayerShell::bind(&globals, &qh).map_err(|_| "compositor lacks wlr-layer-shell".to_owned())?,
        connection,
        qh: qh.clone(),
        loop_handle,
        messages,
        fonts: render::load_fonts()?,
        icons: render::load_icons(),
        model: Model::new(),
        keyboard: None,
        pointer: None,
        window: None,
        backdrop: None,
        scale: 1,
        visibility_generation: 0,
        osd: None,
        osd_volume: backends::Volume::default(),
        osd_generation: 0,
    };
    if matches!(mode, StartMode::Visible) {
        app.show(&qh);
    }
    loop {
        event_loop.dispatch(None, &mut app).map_err(|e| e.to_string())?;
    }
}

/// Copies the pixmap (RGBA) into a fresh shm buffer (BGRA) and commits it.
fn present(window: &mut Window, scale: i32) {
    let (width, height) = (window.pixmap.width() as i32, window.pixmap.height() as i32);
    let Ok((buffer, canvas)) = window.pool.create_buffer(width, height, width * 4, wl_shm::Format::Argb8888) else {
        return;
    };
    for (dst, src) in canvas.chunks_exact_mut(4).zip(window.pixmap.data().chunks_exact(4)) {
        dst.copy_from_slice(&[src[2], src[1], src[0], src[3]]);
    }
    let surface = window.layer.wl_surface();
    surface.set_buffer_scale(scale);
    surface.damage_buffer(0, 0, width, height);
    let _ = buffer.attach_to(surface);
    window.layer.commit();
}

impl App {
    fn on_message(&mut self, message: Msg) {
        match message {
            Msg::Command(Command::Toggle) => self.toggle(),
            Msg::Command(Command::Volume(step)) => self.step_volume(step),
            Msg::Osd(volume) => self.show_osd(volume),
            Msg::Snapshot(snapshot) => self.apply_snapshot(snapshot),
            Msg::Volume(volume) => self.apply_volume(volume),
        }
    }

    fn toggle(&mut self) {
        match self.window {
            Some(_) => self.hide(),
            None => self.show(&self.qh.clone()),
        }
    }

    fn show(&mut self, qh: &QueueHandle<App>) {
        if self.window.is_some() {
            return;
        }
        self.model.reset_transient();
        let layout = ui::layout(&self.model, &self.fonts);
        let (width, height) = (layout.size.0 as u32, layout.size.1 as u32);
        self.backdrop = Some(self.create_backdrop(qh));
        let surface = self.compositor.create_surface(qh);
        let layer = self.layer_shell.create_layer_surface(qh, surface, Layer::Overlay, Some("system-menu"), None);
        layer.set_anchor(Anchor::TOP | Anchor::RIGHT);
        layer.set_margin(TOP_MARGIN, RIGHT_MARGIN, 0, 0);
        layer.set_keyboard_interactivity(KeyboardInteractivity::OnDemand);
        layer.set_size(width, height);
        layer.commit();
        let buffer_bytes = (width * height) as usize * BYTES_PER_PIXEL * (self.scale * self.scale) as usize;
        let (Ok(pool), Some(pixmap)) = (
            SlotPool::new(buffer_bytes * POOL_BUFFER_COUNT, &self.shm),
            Pixmap::new(width * self.scale as u32, height * self.scale as u32),
        ) else {
            return;
        };
        self.window = Some(Window { layer, pool, pixmap, configured: false, had_keyboard_focus: false, shown_at: Instant::now() });
        self.visibility_generation += 1;
        self.refresh();
        self.start_polling(self.visibility_generation);
    }

    fn create_backdrop(&self, qh: &QueueHandle<App>) -> Backdrop {
        let surface = self.compositor.create_surface(qh);
        let layer = self.layer_shell.create_layer_surface(qh, surface, Layer::Overlay, Some("system-menu-backdrop"), None);
        layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
        layer.set_exclusive_zone(-1);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        layer.set_size(0, 0);
        layer.commit();
        Backdrop { layer, pool: None }
    }

    /// Attaches a fully transparent buffer of the configured size; untouched shm pages stay unallocated.
    fn present_backdrop(&mut self, width: u32, height: u32) {
        let Some(backdrop) = self.backdrop.as_mut() else { return };
        let (width, height) = (width as i32, height as i32);
        let Ok(mut pool) = SlotPool::new((width * height) as usize * BYTES_PER_PIXEL, &self.shm) else { return };
        let Ok((buffer, _)) = pool.create_buffer(width, height, width * 4, wl_shm::Format::Argb8888) else { return };
        let surface = backdrop.layer.wl_surface();
        surface.damage_buffer(0, 0, width, height);
        let _ = buffer.attach_to(surface);
        backdrop.layer.commit();
        backdrop.pool = Some(pool);
    }

    fn is_backdrop_surface(&self, surface: &wl_surface::WlSurface) -> bool {
        self.backdrop.as_ref().is_some_and(|backdrop| backdrop.layer.wl_surface() == surface)
    }

    fn hide(&mut self) {
        self.backdrop = None;
        self.window = None;
        self.icons.clear();
    }

    fn refresh(&self) {
        let messages = self.messages.clone();
        thread::spawn(move || {
            let _ = messages.send(Msg::Snapshot(backends::read_snapshot()));
        });
    }

    /// External changes (media keys, other apps) are picked up by polling while visible.
    /// A timer belongs to one visibility generation and drops itself once the popover hides.
    fn start_polling(&self, generation: u64) {
        let schedule = |interval: Duration, tick: fn(&App)| {
            let timer = Timer::from_duration(interval);
            let _ = self.loop_handle.insert_source(timer, move |_, _, app| {
                if app.visibility_generation != generation || app.window.is_none() {
                    return TimeoutAction::Drop;
                }
                tick(app);
                TimeoutAction::ToDuration(interval)
            });
        };
        schedule(VOLUME_POLL_INTERVAL, App::poll_volume);
        schedule(SNAPSHOT_POLL_INTERVAL, App::refresh);
    }

    fn poll_volume(&self) {
        let messages = self.messages.clone();
        thread::spawn(move || {
            let _ = messages.send(Msg::Volume(backends::read_volume()));
        });
    }

    fn refresh_soon(&self) {
        let timer = Timer::from_duration(REFRESH_DELAY);
        let _ = self.loop_handle.insert_source(timer, |_, _, app| {
            app.refresh();
            TimeoutAction::Drop
        });
    }

    fn apply_volume(&mut self, volume: backends::Volume) {
        if self.model.dragging_slider {
            return;
        }
        let Some(snapshot) = self.model.snapshot.as_mut() else { return };
        let percent = if volume.muted { 0.0 } else { volume.percent as f32 };
        if snapshot.volume == volume && self.model.slider_percent == percent {
            return;
        }
        snapshot.volume = volume;
        self.model.slider_percent = percent;
        self.draw();
    }

    fn apply_snapshot(&mut self, snapshot: Snapshot) {
        if self.model.snapshot.as_ref() == Some(&snapshot) && !self.model.dragging_slider {
            return;
        }
        if !self.model.dragging_slider {
            let volume = &snapshot.volume;
            self.model.slider_percent = if volume.muted { 0.0 } else { volume.percent as f32 };
        }
        self.model.snapshot = Some(snapshot);
        self.draw();
    }

    fn draw(&mut self) {
        let Some(window) = self.window.as_mut().filter(|w| w.configured) else { return };
        let layout = ui::layout(&self.model, &self.fonts);
        let scale = self.scale as f32;
        let pixel_size = (layout.size.0 as u32 * self.scale as u32, layout.size.1 as u32 * self.scale as u32);
        if (window.pixmap.width(), window.pixmap.height()) != pixel_size {
            let Some(pixmap) = Pixmap::new(pixel_size.0, pixel_size.1) else { return };
            window.pixmap = pixmap;
            window.layer.set_size(layout.size.0 as u32, layout.size.1 as u32);
        }
        let mut painter = Painter { pixmap: &mut window.pixmap, fonts: &self.fonts, icons: &mut self.icons, scale };
        ui::paint(&mut painter, &self.model, &layout);

        present(window, self.scale);
    }

    fn step_volume(&self, step: backends::VolumeStep) {
        let messages = self.messages.clone();
        thread::spawn(move || {
            let _ = messages.send(Msg::Osd(backends::step_volume(step)));
        });
    }

    /// Shows or refreshes the click-through OSD pill; each call restarts its hide timer.
    fn show_osd(&mut self, volume: backends::Volume) {
        self.osd_volume = volume;
        self.osd_generation += 1;
        if self.osd.is_none() {
            self.osd = self.create_osd();
        }
        self.draw_osd();
        let generation = self.osd_generation;
        let _ = self.loop_handle.insert_source(Timer::from_duration(OSD_HIDE_DELAY), move |_, _, app| {
            if app.osd_generation == generation {
                app.hide_osd();
            }
            TimeoutAction::Drop
        });
    }

    fn create_osd(&self) -> Option<Window> {
        let layout = osd::layout(&self.fonts);
        let (width, height) = (layout.size.0 as u32, layout.size.1 as u32);
        let surface = self.compositor.create_surface(&self.qh);
        let layer = self.layer_shell.create_layer_surface(&self.qh, surface, Layer::Overlay, Some("system-menu-osd"), None);
        layer.set_anchor(Anchor::BOTTOM);
        layer.set_margin(0, 0, OSD_BOTTOM_MARGIN, 0);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        layer.set_size(width, height);
        if let Ok(empty_input) = Region::new(&self.compositor) {
            layer.set_input_region(Some(empty_input.wl_region()));
        }
        layer.commit();
        let buffer_bytes = (width * height) as usize * BYTES_PER_PIXEL * (self.scale * self.scale) as usize;
        let pool = SlotPool::new(buffer_bytes * POOL_BUFFER_COUNT, &self.shm).ok()?;
        let pixmap = Pixmap::new(width * self.scale as u32, height * self.scale as u32)?;
        Some(Window { layer, pool, pixmap, configured: false, had_keyboard_focus: false, shown_at: Instant::now() })
    }

    fn hide_osd(&mut self) {
        self.osd = None;
        if self.window.is_none() {
            self.icons.clear();
        }
    }

    fn draw_osd(&mut self) {
        let Some(window) = self.osd.as_mut().filter(|w| w.configured) else { return };
        let layout = osd::layout(&self.fonts);
        let mut painter = Painter { pixmap: &mut window.pixmap, fonts: &self.fonts, icons: &mut self.icons, scale: self.scale as f32 };
        osd::paint(&mut painter, &self.osd_volume, &layout);
        present(window, self.scale);
    }

    fn is_osd_surface(&self, layer: &LayerSurface) -> bool {
        self.osd.as_ref().is_some_and(|osd| osd.layer.wl_surface() == layer.wl_surface())
    }

    fn pointer_moved(&mut self, x: f32, y: f32) {
        let layout = ui::layout(&self.model, &self.fonts);
        let hover = layout.hit_test(x, y);
        let mut changed = hover != self.model.hover;
        self.model.hover = hover;
        if self.model.dragging_slider {
            changed |= self.drag_slider(x, &layout);
        }
        if changed {
            self.draw();
        }
    }

    fn drag_slider(&mut self, x: f32, layout: &ui::Layout) -> bool {
        let trough = layout.slider;
        let knob = crate::theme::SLIDER_HEIGHT;
        let fraction = ((x - trough.x - knob / 2.0) / (trough.w - knob)).clamp(0.0, 1.0);
        let percent = (fraction * backends::MAX_VOLUME_PERCENT).round();
        if percent == self.model.slider_percent {
            return false;
        }
        self.model.slider_percent = percent;
        backends::set_volume(percent as u32);
        true
    }

    fn pointer_pressed(&mut self, x: f32, y: f32) {
        let layout = ui::layout(&self.model, &self.fonts);
        let hit = layout.hit_test(x, y);
        self.model.pressed = hit;
        if hit == Some(Hit::Slider) {
            self.model.dragging_slider = true;
            self.drag_slider(x, &layout);
        }
        self.draw();
    }

    fn pointer_released(&mut self, x: f32, y: f32) {
        let layout = ui::layout(&self.model, &self.fonts);
        let hit = layout.hit_test(x, y);
        let pressed = self.model.pressed.take();
        self.model.dragging_slider = false;
        match hit.filter(|hit| Some(*hit) == pressed) {
            Some(hit) => self.activate(hit),
            None => self.draw(),
        }
    }

    fn activate(&mut self, hit: Hit) {
        let snapshot = self.model.snapshot.clone();
        match (hit, snapshot) {
            (Hit::Mute, _) => {
                backends::toggle_mute();
                self.refresh_soon();
            }
            (Hit::Output, _) => self.model.output_expanded = !self.model.output_expanded,
            (Hit::Device(index), Some(s)) => {
                self.model.output_expanded = false;
                if let Some(sink) = s.sinks.get(index).filter(|sink| !sink.is_default) {
                    backends::set_default_sink(sink.id);
                    self.refresh_soon();
                }
            }
            (Hit::Wifi, Some(s)) => {
                backends::set_wifi(!s.wifi.enabled);
                self.refresh_soon();
            }
            (Hit::Bluetooth, Some(s)) => {
                backends::set_bluetooth(!s.bluetooth.enabled);
                self.refresh_soon();
            }
            (Hit::Profile, Some(s)) => {
                backends::set_power_profile(backends::next_power_profile(&s.profile, &s.profiles));
                self.refresh_soon();
            }
            (Hit::Settings, _) => {
                backends::open_settings();
                return self.hide();
            }
            (Hit::Action(index), _) => return self.activate_action(index),
            (Hit::Cancel, _) => self.model.confirming = None,
            (Hit::Confirm, _) => {
                if let Some(index) = self.model.confirming {
                    backends::run_power_action(&self.model.actions[index]);
                    return self.hide();
                }
            }
            _ => {}
        }
        self.draw();
    }

    fn activate_action(&mut self, index: usize) {
        let action = &self.model.actions[index];
        if !action.needs_confirmation {
            backends::run_power_action(action);
            return self.hide();
        }
        self.model.confirming = Some(index);
        self.draw();
    }
}

impl CompositorHandler for App {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, factor: i32) {
        if factor == self.scale {
            return;
        }
        self.scale = factor;
        self.resize_pixmap();
        self.draw();
        self.draw_osd();
    }
    fn transform_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: wl_output::Transform) {}
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {}
    fn surface_enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
    fn surface_leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
}

impl App {
    fn resize_pixmap(&mut self) {
        let layout = ui::layout(&self.model, &self.fonts);
        let scale = self.scale as u32;
        if let Some(window) = self.window.as_mut() {
            if let Some(pixmap) = Pixmap::new(layout.size.0 as u32 * scale, layout.size.1 as u32 * scale) {
                window.pixmap = pixmap;
            }
        }
        let osd_size = osd::layout(&self.fonts).size;
        if let Some(window) = self.osd.as_mut() {
            if let Some(pixmap) = Pixmap::new(osd_size.0 as u32 * scale, osd_size.1 as u32 * scale) {
                window.pixmap = pixmap;
            }
        }
    }
}

impl LayerShellHandler for App {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        if self.is_backdrop_surface(layer.wl_surface()) {
            return self.hide();
        }
        match self.is_osd_surface(layer) {
            true => self.hide_osd(),
            false => self.hide(),
        }
    }

    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface, configure: LayerSurfaceConfigure, _: u32) {
        if self.is_backdrop_surface(layer.wl_surface()) {
            let (width, height) = configure.new_size;
            return self.present_backdrop(width, height);
        }
        if self.is_osd_surface(layer) {
            if let Some(window) = self.osd.as_mut() {
                window.configured = true;
            }
            return self.draw_osd();
        }
        if let Some(window) = self.window.as_mut() {
            window.configured = true;
        }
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
            self.keyboard = self.seat_state.get_keyboard(qh, &seat, None).ok();
        }
        if capability == Capability::Pointer && self.pointer.is_none() {
            let cursor_surface = self.compositor.create_surface(qh);
            self.pointer = self
                .seat_state
                .get_pointer_with_theme(qh, &seat, self.shm.wl_shm(), cursor_surface, ThemeSpec::System)
                .ok();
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
    fn enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: &wl_surface::WlSurface, _: u32, _: &[u32], _: &[Keysym]) {
        if let Some(window) = self.window.as_mut() {
            window.had_keyboard_focus = true;
        }
    }
    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: &wl_surface::WlSurface, _: u32) {
        if self.window.as_ref().is_some_and(|w| w.had_keyboard_focus && w.shown_at.elapsed() > FOCUS_LOSS_GRACE) {
            self.hide();
        }
    }
    fn press_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, event: KeyEvent) {
        if event.keysym == Keysym::Escape {
            self.hide();
        }
    }
    fn release_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, _: KeyEvent) {}
    fn update_modifiers(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, _: Modifiers, _: RawModifiers, _: u32) {}
    fn repeat_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, _: KeyEvent) {}
}

impl PointerHandler for App {
    fn pointer_frame(&mut self, connection: &Connection, _: &QueueHandle<Self>, _: &wl_pointer::WlPointer, events: &[PointerEvent]) {
        for event in events {
            if self.is_backdrop_surface(&event.surface) {
                if matches!(event.kind, PointerEventKind::Press { .. }) {
                    self.hide();
                }
                continue;
            }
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
                PointerEventKind::Press { button: BTN_LEFT, .. } => self.pointer_pressed(x, y),
                PointerEventKind::Release { button: BTN_LEFT, .. } => self.pointer_released(x, y),
                _ => {}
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
delegate_keyboard!(App);
delegate_pointer!(App);
delegate_layer!(App);
delegate_registry!(App);
