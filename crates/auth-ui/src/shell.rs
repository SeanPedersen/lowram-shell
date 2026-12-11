//! Wayland side: locks the session, keeps one lock surface per output, feeds input into the
//! model, and turns the screens off after inactivity. Buffers are the only large allocation.

use crate::Controller;
use crate::backdrop::Backdrop;
use crate::state::{Command, Key, Model, Reply};
use crate::ui::{self, Assets};
use gfx::{Pixmap, clock};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    delegate_compositor, delegate_keyboard, delegate_output, delegate_pointer, delegate_registry, delegate_seat,
    delegate_session_lock, delegate_shm,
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
    session_lock::{SessionLock, SessionLockHandler, SessionLockState, SessionLockSurface, SessionLockSurfaceConfigure},
    shm::{Shm, ShmHandler, slot::SlotPool},
};
use std::time::{Duration, Instant};
use wayland_client::{
    Connection, Dispatch, QueueHandle,
    globals::registry_queue_init,
    protocol::{wl_keyboard, wl_output, wl_pointer, wl_seat, wl_shm, wl_surface},
};
use wayland_protocols_wlr::output_power_management::v1::client::{
    zwlr_output_power_manager_v1::ZwlrOutputPowerManagerV1,
    zwlr_output_power_v1::{Mode as PowerMode, ZwlrOutputPowerV1},
};

const BYTES_PER_PIXEL: usize = 4;
const IDLE_CHECK_INTERVAL: Duration = Duration::from_secs(5);
/// Pointer jitter right after locking must not wake screens that were just switched off.
const WAKE_GRACE: Duration = Duration::from_millis(800);

pub type ReplySender = Sender<Reply>;

pub struct Options {
    pub backdrop: Backdrop,
    /// Switch the screens off after this long without input.
    pub blank_after: Duration,
    /// Switch the screens off as soon as the lock is up (idle-triggered lock).
    pub start_blanked: bool,
}

struct Pane {
    output: wl_output::WlOutput,
    surface: SessionLockSurface,
    pool: Option<SlotPool>,
    size: (u32, u32),
    scale: i32,
    power: Option<ZwlrOutputPowerV1>,
}

struct App<C: Controller> {
    registry_state: RegistryState,
    seat_state: SeatState,
    output_state: OutputState,
    compositor: CompositorState,
    shm: Shm,
    power_manager: Option<ZwlrOutputPowerManagerV1>,
    connection: Connection,
    loop_handle: LoopHandle<'static, App<C>>,
    replies: ReplySender,
    lock: SessionLock,
    panes: Vec<Pane>,
    model: Model,
    assets: Assets,
    options: Options,
    controller: C,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    pointer: Option<ThemedPointer>,
    modifiers: Modifiers,
    last_input: Instant,
    blanked: bool,
    finished: Option<Result<(), String>>,
}

/// Locks the session and runs until the controller grants access.
pub fn run<C: Controller>(model: Model, options: Options, controller: C) -> Result<(), String> {
    let connection = Connection::connect_to_env().map_err(|e| e.to_string())?;
    let (globals, event_queue) = registry_queue_init::<App<C>>(&connection).map_err(|e| e.to_string())?;
    let qh = event_queue.handle();
    let mut event_loop: EventLoop<App<C>> = EventLoop::try_new().map_err(|e| e.to_string())?;
    let loop_handle = event_loop.handle();
    WaylandSource::new(connection.clone(), event_queue).insert(loop_handle.clone()).map_err(|e| e.to_string())?;

    let (replies, receiver) = channel::channel::<Reply>();
    loop_handle
        .insert_source(receiver, |event, _, app| {
            if let ChannelEvent::Msg(reply) = event {
                app.on_reply(reply);
            }
        })
        .map_err(|e| e.to_string())?;

    let lock = SessionLockState::new(&globals, &qh)
        .lock(&qh)
        .map_err(|_| "compositor lacks ext-session-lock".to_owned())?;
    let mut app = App {
        registry_state: RegistryState::new(&globals),
        seat_state: SeatState::new(&globals, &qh),
        output_state: OutputState::new(&globals, &qh),
        compositor: CompositorState::bind(&globals, &qh).map_err(|e| e.to_string())?,
        shm: Shm::bind(&globals, &qh).map_err(|e| e.to_string())?,
        power_manager: globals.bind(&qh, 1..=1, ()).ok(),
        connection,
        loop_handle: loop_handle.clone(),
        replies,
        lock,
        panes: Vec::new(),
        model,
        assets: Assets::load()?,
        options,
        controller,
        keyboard: None,
        pointer: None,
        modifiers: Modifiers::default(),
        last_input: Instant::now(),
        blanked: false,
        finished: None,
    };
    app.model.battery_percent = read_battery_percent();
    start_timers(&loop_handle)?;

    while app.finished.is_none() {
        event_loop.dispatch(None, &mut app).map_err(|e| e.to_string())?;
    }
    app.finished.take().unwrap_or(Ok(()))
}

fn start_timers<C: Controller>(handle: &LoopHandle<'static, App<C>>) -> Result<(), String> {
    handle
        .insert_source(Timer::from_duration(clock::until_next_minute()), |_, _, app: &mut App<C>| {
            app.model.battery_percent = read_battery_percent();
            app.draw();
            TimeoutAction::ToDuration(clock::until_next_minute())
        })
        .map_err(|e| e.to_string())?;
    handle
        .insert_source(Timer::from_duration(IDLE_CHECK_INTERVAL), |_, _, app: &mut App<C>| {
            app.blank_if_idle();
            TimeoutAction::ToDuration(IDLE_CHECK_INTERVAL)
        })
        .map_err(|e| e.to_string())?;
    Ok(())
}

fn read_battery_percent() -> Option<u8> {
    let supplies = std::fs::read_dir("/sys/class/power_supply").ok()?;
    supplies.flatten().find_map(|supply| {
        let read = |file: &str| std::fs::read_to_string(supply.path().join(file)).ok();
        // Mice and headsets report batteries too; theirs have a "Device" scope.
        let system = read("type")?.trim() == "Battery" && read("scope").is_none_or(|scope| scope.trim() != "Device");
        system.then(|| read("capacity")?.trim().parse().ok())?
    })
}

fn run_power_action(verb: &str) {
    if let Ok(mut child) = std::process::Command::new("systemctl").arg(verb).spawn() {
        std::thread::spawn(move || child.wait());
    }
}

impl<C: Controller> App<C> {
    fn add_pane(&mut self, qh: &QueueHandle<Self>, output: wl_output::WlOutput) {
        if self.panes.iter().any(|pane| pane.output == output) {
            return;
        }
        let scale = self.output_state.info(&output).map_or(1, |info| info.scale_factor);
        let surface = self.lock.create_lock_surface(self.compositor.create_surface(qh), &output, qh);
        let power = self.power_manager.as_ref().map(|manager| manager.get_output_power(&output, qh, ()));
        self.panes.push(Pane { output, surface, pool: None, size: (0, 0), scale, power });
    }

    fn draw(&mut self) {
        for index in 0..self.panes.len() {
            self.draw_pane(index);
        }
    }

    fn draw_pane(&mut self, index: usize) {
        let pane = &mut self.panes[index];
        let (width, height) = pane.size;
        if width == 0 || height == 0 {
            return;
        }
        let (pixel_width, pixel_height) = (width * pane.scale as u32, height * pane.scale as u32);
        let Some(mut pixmap) = Pixmap::new(pixel_width, pixel_height) else { return };
        let layout = ui::layout(&self.model, width as f32, height as f32);
        ui::paint(&mut pixmap, &mut self.assets, &self.options.backdrop, &self.model, &layout, pane.scale as f32);

        if pane.pool.is_none() {
            let bytes = (pixel_width * pixel_height) as usize * BYTES_PER_PIXEL;
            pane.pool = SlotPool::new(bytes, &self.shm).ok();
        }
        let Some(pool) = pane.pool.as_mut() else { return };
        let stride = pixel_width as i32 * BYTES_PER_PIXEL as i32;
        let Ok((buffer, canvas)) = pool.create_buffer(pixel_width as i32, pixel_height as i32, stride, wl_shm::Format::Argb8888) else {
            return;
        };
        for (dst, src) in canvas.chunks_exact_mut(BYTES_PER_PIXEL).zip(pixmap.data().chunks_exact(BYTES_PER_PIXEL)) {
            dst.copy_from_slice(&[src[2], src[1], src[0], src[3]]);
        }
        let surface = pane.surface.wl_surface();
        surface.set_buffer_scale(pane.scale);
        surface.damage_buffer(0, 0, pixel_width as i32, pixel_height as i32);
        let _ = buffer.attach_to(surface);
        surface.commit();
    }

    fn set_blanked(&mut self, blanked: bool) {
        if self.blanked == blanked {
            return;
        }
        self.blanked = blanked;
        let mode = if blanked { PowerMode::Off } else { PowerMode::On };
        for power in self.panes.iter().filter_map(|pane| pane.power.as_ref()) {
            power.set_mode(mode);
        }
    }

    fn blank_if_idle(&mut self) {
        if self.blanked || self.model.busy || self.last_input.elapsed() < self.options.blank_after {
            return;
        }
        if let Some(command) = self.model.rest() {
            self.execute(command);
        }
        self.draw();
        self.set_blanked(true);
    }

    /// Registers user activity; `true` means it only woke the screen and must not act further.
    fn wake(&mut self) -> bool {
        if self.blanked && self.last_input.elapsed() < WAKE_GRACE {
            return true;
        }
        self.last_input = Instant::now();
        let was_blanked = self.blanked;
        self.set_blanked(false);
        was_blanked
    }

    fn execute(&mut self, command: Command) {
        match command {
            Command::Submit => {
                let secret = std::mem::take(&mut self.model.secret);
                // The field keeps its dots while the check runs.
                self.model.secret.push(&"•".repeat(secret.char_count()));
                self.controller.submit(&self.model, secret, self.replies.clone());
            }
            Command::Cancel => self.controller.cancel(),
            Command::Power(action) => run_power_action(action.systemctl_verb()),
        }
    }

    fn on_reply(&mut self, reply: Reply) {
        self.last_input = Instant::now();
        if !self.model.apply(reply) {
            return self.draw();
        }
        self.lock.unlock();
        // The unlock request must reach the compositor before the process exits.
        self.finished = Some(self.connection.roundtrip().map(|_| ()).map_err(|e| e.to_string()));
    }

    fn handle_key(&mut self, event: &KeyEvent) {
        if self.wake() {
            return;
        }
        let key = match event.keysym {
            Keysym::Return | Keysym::KP_Enter => Key::Enter,
            Keysym::Escape => Key::Escape,
            Keysym::BackSpace if self.modifiers.ctrl => Key::ClearField,
            Keysym::BackSpace => Key::Backspace,
            Keysym::u if self.modifiers.ctrl => Key::ClearField,
            Keysym::Up => Key::Previous,
            Keysym::Down => Key::Next,
            Keysym::Tab if self.modifiers.shift => Key::BackTab,
            Keysym::Tab => Key::Tab,
            Keysym::ISO_Left_Tab => Key::BackTab,
            _ if self.modifiers.ctrl || self.modifiers.alt || self.modifiers.logo => return,
            _ => match event.utf8.as_deref() {
                Some(text) if !text.is_empty() => Key::Text(text),
                _ => return,
            },
        };
        if let Some(command) = self.model.key(key) {
            self.execute(command);
        }
        self.draw();
    }

    fn pane_size(&self, surface: &wl_surface::WlSurface) -> Option<(f32, f32)> {
        let pane = self.panes.iter().find(|pane| pane.surface.wl_surface() == surface)?;
        Some((pane.size.0 as f32, pane.size.1 as f32))
    }

    fn handle_pointer(&mut self, event: &PointerEvent) {
        let Some((width, height)) = self.pane_size(&event.surface) else { return };
        let (x, y) = (event.position.0 as f32, event.position.1 as f32);
        let hit = ui::layout(&self.model, width, height).hit_test(x, y);
        match event.kind {
            PointerEventKind::Motion { .. } => {
                self.wake();
                if hit != self.model.hover {
                    self.model.hover = hit;
                    self.draw();
                }
            }
            PointerEventKind::Press { button: BTN_LEFT, .. } => {
                if self.wake() {
                    return;
                }
                if let Some(command) = self.model.click(hit) {
                    self.execute(command);
                }
                self.draw();
            }
            _ => {}
        }
    }
}

impl<C: Controller> SessionLockHandler for App<C> {
    fn locked(&mut self, _: &Connection, _: &QueueHandle<Self>, _: SessionLock) {
        self.controller.locked();
        if self.options.start_blanked {
            self.set_blanked(true);
            self.last_input = Instant::now();
        }
    }

    fn finished(&mut self, _: &Connection, _: &QueueHandle<Self>, _: SessionLock) {
        self.finished = Some(Err("the compositor refused the lock (already locked?)".to_owned()));
    }

    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, surface: SessionLockSurface, configure: SessionLockSurfaceConfigure, _: u32) {
        let Some(index) = self.panes.iter().position(|pane| pane.surface.wl_surface() == surface.wl_surface()) else { return };
        let pane = &mut self.panes[index];
        pane.size = configure.new_size;
        pane.pool = None;
        self.draw_pane(index);
    }
}

impl<C: Controller> CompositorHandler for App<C> {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, surface: &wl_surface::WlSurface, factor: i32) {
        let Some(index) = self.panes.iter().position(|pane| pane.surface.wl_surface() == surface) else { return };
        if self.panes[index].scale == factor {
            return;
        }
        self.panes[index].scale = factor;
        self.panes[index].pool = None;
        self.draw_pane(index);
    }
    fn transform_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: wl_output::Transform) {}
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {}
    fn surface_enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
    fn surface_leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
}

impl<C: Controller> OutputHandler for App<C> {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.output_state
    }
    fn new_output(&mut self, _: &Connection, qh: &QueueHandle<Self>, output: wl_output::WlOutput) {
        self.add_pane(qh, output);
    }
    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_output::WlOutput) {}
    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, output: wl_output::WlOutput) {
        self.panes.retain(|pane| pane.output != output);
    }
}

impl<C: Controller> SeatHandler for App<C> {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
    fn new_capability(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat, capability: Capability) {
        if capability == Capability::Keyboard && self.keyboard.is_none() {
            let repeat = Box::new(|app: &mut Self, _: &wl_keyboard::WlKeyboard, event: KeyEvent| app.handle_key(&event));
            self.keyboard = self.seat_state.get_keyboard_with_repeat(qh, &seat, None, self.loop_handle.clone(), repeat).ok();
        }
        if capability == Capability::Pointer && self.pointer.is_none() {
            let cursor_surface = self.compositor.create_surface(qh);
            self.pointer = self.seat_state.get_pointer_with_theme(qh, &seat, self.shm.wl_shm(), cursor_surface, ThemeSpec::System).ok();
        }
    }
    fn remove_capability(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat, capability: Capability) {
        if capability == Capability::Keyboard {
            self.keyboard = None;
        }
        if capability == Capability::Pointer {
            self.pointer = None;
        }
    }
    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: wl_seat::WlSeat) {}
}

impl<C: Controller> KeyboardHandler for App<C> {
    fn enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: &wl_surface::WlSurface, _: u32, _: &[u32], _: &[Keysym]) {}
    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: &wl_surface::WlSurface, _: u32) {}
    fn press_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, event: KeyEvent) {
        self.handle_key(&event);
    }
    fn repeat_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, event: KeyEvent) {
        self.handle_key(&event);
    }
    fn release_key(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, _: KeyEvent) {}
    fn update_modifiers(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_keyboard::WlKeyboard, _: u32, modifiers: Modifiers, _: RawModifiers, _: u32) {
        self.modifiers = modifiers;
        if self.model.caps_lock != modifiers.caps_lock {
            self.model.caps_lock = modifiers.caps_lock;
            self.draw();
        }
    }
}

impl<C: Controller> PointerHandler for App<C> {
    fn pointer_frame(&mut self, conn: &Connection, _: &QueueHandle<Self>, _: &wl_pointer::WlPointer, events: &[PointerEvent]) {
        for event in events {
            if matches!(event.kind, PointerEventKind::Enter { .. })
                && let Some(pointer) = &self.pointer
            {
                let _ = pointer.set_cursor(conn, CursorIcon::Default);
            }
            self.handle_pointer(event);
        }
    }
}

impl<C: Controller> ShmHandler for App<C> {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl<C: Controller> ProvidesRegistryState for App<C> {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry_state
    }
    registry_handlers![OutputState, SeatState];
}

impl<C: Controller> Dispatch<ZwlrOutputPowerManagerV1, ()> for App<C> {
    fn event(_: &mut Self, _: &ZwlrOutputPowerManagerV1, _: <ZwlrOutputPowerManagerV1 as wayland_client::Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl<C: Controller> Dispatch<ZwlrOutputPowerV1, ()> for App<C> {
    fn event(_: &mut Self, _: &ZwlrOutputPowerV1, _: <ZwlrOutputPowerV1 as wayland_client::Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

delegate_compositor!(@<C: Controller> App<C>);
delegate_output!(@<C: Controller> App<C>);
delegate_shm!(@<C: Controller> App<C>);
delegate_seat!(@<C: Controller> App<C>);
delegate_keyboard!(@<C: Controller> App<C>);
delegate_pointer!(@<C: Controller> App<C>);
delegate_session_lock!(@<C: Controller> App<C>);
delegate_registry!(@<C: Controller> App<C>);
