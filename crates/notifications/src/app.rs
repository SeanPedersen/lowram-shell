//! Wayland side: one layer surface for the whole stack (top-right, below the top bar), input,
//! shm buffers, xdg-activation tokens and the calloop loop. The surface and its buffers exist
//! only while notifications are shown; one timer runs only while a visible notification can expire.

use crate::bus::{self, CloseReason, Event, Signal};
use crate::model::{DEFAULT_ACTION, Stack};
use crate::render;
use crate::theme::{RIGHT_MARGIN, TOP_MARGIN};
use crate::ui::{self, Hit, Layout, Painter};
use futures_channel::mpsc::UnboundedSender;
use gfx::{Area, Fonts, Icons, Pixmap};
use smithay_client_toolkit::{
    activation::{ActivationHandler, ActivationState, RequestData, RequestDataExt},
    compositor::{CompositorHandler, CompositorState, Region},
    delegate_activation, delegate_compositor, delegate_layer, delegate_output, delegate_pointer, delegate_registry,
    delegate_seat, delegate_shm,
    output::{OutputHandler, OutputState},
    reexports::{
        calloop::{
            EventLoop, LoopHandle,
            channel::{self, Event as ChannelEvent},
            timer::{TimeoutAction, Timer},
        },
        calloop_wayland_source::WaylandSource,
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        Capability, SeatHandler, SeatState,
        pointer::{BTN_LEFT, BTN_MIDDLE, BTN_RIGHT, CursorIcon, PointerEvent, PointerEventKind, PointerHandler, ThemeSpec, ThemedPointer},
    },
    shell::{
        WaylandSurface,
        wlr_layer::{Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface, LayerSurfaceConfigure},
    },
    shm::{Shm, ShmHandler, slot::SlotPool},
};
use std::time::{Duration, Instant};
use wayland_client::{
    Connection, QueueHandle,
    globals::registry_queue_init,
    protocol::{wl_output, wl_pointer, wl_seat, wl_shm, wl_surface},
};

/// After the pointer leaves, running timeouts get at least this long so the user can read on.
const LEAVE_GRACE: Duration = Duration::from_millis(2000);
const BYTES_PER_PIXEL: usize = 4;
const POOL_BUFFER_COUNT: usize = 2;
const LAYER_NAMESPACE: &str = "notifications";

struct Window {
    layer: LayerSurface,
    pool: SlotPool,
    pixmap: Pixmap,
    configured: bool,
    input_areas: Vec<Area>,
}

/// An action click waiting for its xdg-activation token.
struct ActionRequest {
    request: RequestData,
    id: u32,
    key: String,
    close: bool,
}

impl RequestDataExt for ActionRequest {
    fn app_id(&self) -> Option<&str> {
        self.request.app_id()
    }
    fn seat_and_serial(&self) -> Option<(&wl_seat::WlSeat, u32)> {
        self.request.seat_and_serial()
    }
    fn surface(&self) -> Option<&wl_surface::WlSurface> {
        self.request.surface()
    }
}

struct Pointer {
    themed: ThemedPointer,
    seat: wl_seat::WlSeat,
    position: Option<(f32, f32)>,
    pressed: Option<(Hit, u32)>,
}

struct App {
    registry_state: RegistryState,
    seat_state: SeatState,
    output_state: OutputState,
    compositor: CompositorState,
    shm: Shm,
    layer_shell: LayerShell,
    activation: Option<ActivationState>,
    qh: QueueHandle<App>,
    loop_handle: LoopHandle<'static, App>,
    signals: UnboundedSender<Signal>,
    fonts: Fonts,
    icons: Icons,
    stack: Stack,
    window: Option<Window>,
    pointer: Option<Pointer>,
    hover: Option<Hit>,
    scale: i32,
    expiry_generation: u64,
    fatal: Option<String>,
}

pub fn run() -> Result<(), String> {
    let connection = Connection::connect_to_env().map_err(|e| e.to_string())?;
    let (globals, event_queue) = registry_queue_init(&connection).map_err(|e| e.to_string())?;
    let qh = event_queue.handle();
    let mut event_loop: EventLoop<App> = EventLoop::try_new().map_err(|e| e.to_string())?;
    let loop_handle = event_loop.handle();
    WaylandSource::new(connection, event_queue).insert(loop_handle.clone()).map_err(|e| e.to_string())?;

    let (events, receiver) = channel::channel::<Event>();
    loop_handle
        .insert_source(receiver, |event, _, app| {
            if let ChannelEvent::Msg(event) = event {
                app.on_bus_event(event);
            }
        })
        .map_err(|e| e.to_string())?;

    let mut app = App {
        registry_state: RegistryState::new(&globals),
        seat_state: SeatState::new(&globals, &qh),
        output_state: OutputState::new(&globals, &qh),
        compositor: CompositorState::bind(&globals, &qh).map_err(|e| e.to_string())?,
        shm: Shm::bind(&globals, &qh).map_err(|e| e.to_string())?,
        layer_shell: LayerShell::bind(&globals, &qh).map_err(|_| "compositor lacks wlr-layer-shell".to_owned())?,
        activation: ActivationState::bind(&globals, &qh).ok(),
        qh,
        loop_handle,
        signals: bus::spawn(events),
        fonts: render::load_fonts()?,
        icons: render::load_icons(),
        stack: Stack::default(),
        window: None,
        pointer: None,
        hover: None,
        scale: 1,
        expiry_generation: 0,
        fatal: None,
    };
    loop {
        event_loop.dispatch(None, &mut app).map_err(|e| e.to_string())?;
        if let Some(error) = app.fatal.take() {
            return Err(error);
        }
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
    fn layout(&self) -> Layout {
        ui::layout(&self.stack, &self.fonts)
    }

    fn signal(&self, signal: Signal) {
        let _ = self.signals.unbounded_send(signal);
    }

    fn on_bus_event(&mut self, event: Event) {
        match event {
            Event::Notify(notification) => self.stack.upsert(notification),
            Event::Close(id) => {
                if self.stack.remove(id).is_none() {
                    return;
                }
                self.signal(Signal::Closed { id, reason: CloseReason::Requested });
            }
            Event::Failed(error) => return self.fatal = Some(error),
        }
        self.stack_changed();
    }

    /// Single place that reconciles surface, timers and pixels with the stack.
    fn stack_changed(&mut self) {
        self.expiry_generation += 1;
        if self.stack.is_empty() {
            self.window = None;
            self.hover = None;
            self.icons.clear();
            return;
        }
        if !self.pointer_inside() {
            self.stack.start_timers(Instant::now());
        }
        self.schedule_expiry();
        if self.window.is_none() {
            self.window = self.create_window();
        }
        self.refresh_hover();
        self.draw();
    }

    fn pointer_inside(&self) -> bool {
        self.pointer.as_ref().is_some_and(|pointer| pointer.position.is_some())
    }

    fn schedule_expiry(&self) {
        let Some(deadline) = self.stack.next_deadline() else { return };
        let generation = self.expiry_generation;
        let _ = self.loop_handle.insert_source(Timer::from_deadline(deadline), move |_, _, app| {
            if app.expiry_generation == generation {
                app.expire();
            }
            TimeoutAction::Drop
        });
    }

    /// Hovering suspends expiry; leaving resumes it with a grace period.
    fn expire(&mut self) {
        if self.pointer_inside() {
            return;
        }
        let expired = self.stack.take_expired(Instant::now());
        for &id in &expired {
            self.signal(Signal::Closed { id, reason: CloseReason::Expired });
        }
        self.stack_changed();
    }

    fn create_window(&self) -> Option<Window> {
        let layout = self.layout();
        let (width, height) = (layout.size.0 as u32, layout.size.1 as u32);
        let surface = self.compositor.create_surface(&self.qh);
        let layer = self.layer_shell.create_layer_surface(&self.qh, surface, Layer::Top, Some(LAYER_NAMESPACE), None);
        layer.set_anchor(Anchor::TOP | Anchor::RIGHT);
        layer.set_margin(TOP_MARGIN, RIGHT_MARGIN, 0, 0);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        layer.set_size(width, height);
        layer.commit();
        let scale = self.scale as u32;
        let buffer_bytes = (width * height * scale * scale) as usize * BYTES_PER_PIXEL;
        let pool = SlotPool::new(buffer_bytes * POOL_BUFFER_COUNT, &self.shm).ok()?;
        let pixmap = Pixmap::new(width * scale, height * scale)?;
        Some(Window { layer, pool, pixmap, configured: false, input_areas: Vec::new() })
    }

    fn update_input_region(&self, window: &mut Window, layout: &Layout) {
        let areas = layout.input_areas();
        if areas == window.input_areas {
            return;
        }
        let Ok(region) = Region::new(&self.compositor) else { return };
        for area in &areas {
            region.add(area.x as i32, area.y as i32, area.w.ceil() as i32, area.h.ceil() as i32);
        }
        window.layer.set_input_region(Some(region.wl_region()));
        window.input_areas = areas;
    }

    fn draw(&mut self) {
        let layout = self.layout();
        let Some(mut window) = self.window.take() else { return };
        if window.configured {
            self.draw_into(&mut window, &layout);
        }
        self.window = Some(window);
    }

    fn draw_into(&mut self, window: &mut Window, layout: &Layout) {
        let scale = self.scale as u32;
        let pixel_size = (layout.size.0 as u32 * scale, layout.size.1 as u32 * scale);
        if (window.pixmap.width(), window.pixmap.height()) != pixel_size {
            let Some(pixmap) = Pixmap::new(pixel_size.0, pixel_size.1) else { return };
            window.pixmap = pixmap;
            window.layer.set_size(layout.size.0 as u32, layout.size.1 as u32);
        }
        self.update_input_region(window, layout);
        let mut painter = Painter { pixmap: &mut window.pixmap, fonts: &self.fonts, icons: &mut self.icons, scale: self.scale as f32 };
        ui::paint(&mut painter, &self.stack, layout, self.hover);
        present(window, self.scale);
    }

    /// Recomputes the hover target, e.g. after cards moved under a resting pointer.
    fn refresh_hover(&mut self) {
        let position = self.pointer.as_ref().and_then(|pointer| pointer.position);
        self.hover = position.and_then(|(x, y)| self.layout().hit_test(x, y));
    }

    fn pointer_moved(&mut self, position: Option<(f32, f32)>) {
        if let Some(pointer) = self.pointer.as_mut() {
            pointer.position = position;
        }
        let previous = self.hover;
        self.refresh_hover();
        if self.hover != previous {
            self.draw();
        }
    }

    fn pointer_left(&mut self) {
        if let Some(pointer) = self.pointer.as_mut() {
            pointer.pressed = None;
        }
        self.pointer_moved(None);
        let now = Instant::now();
        self.stack.start_timers(now);
        self.stack.defer_deadlines(now + LEAVE_GRACE);
        self.expiry_generation += 1;
        self.schedule_expiry();
    }

    fn pointer_released(&mut self, button: u32) {
        let Some((pressed, serial)) = self.pointer.as_mut().and_then(|pointer| pointer.pressed.take()) else { return };
        if self.hover != Some(pressed) {
            return;
        }
        match (pressed, button) {
            (Hit::ClearAll, BTN_LEFT) => self.clear_all(),
            (Hit::Action(id, index), BTN_LEFT) => self.invoke_action(id, index, serial),
            (Hit::Card(id), BTN_LEFT) => self.activate_card(id, serial),
            (hit, BTN_LEFT | BTN_MIDDLE | BTN_RIGHT) => {
                if let Some(id) = hit.card() {
                    self.dismiss(id);
                }
            }
            _ => {}
        }
    }

    fn dismiss(&mut self, id: u32) {
        if self.stack.remove(id).is_some() {
            self.signal(Signal::Closed { id, reason: CloseReason::Dismissed });
        }
        self.stack_changed();
    }

    fn clear_all(&mut self) {
        for id in self.stack.clear() {
            self.signal(Signal::Closed { id, reason: CloseReason::Dismissed });
        }
        self.stack_changed();
    }

    /// A click on the card runs its default action, or just dismisses it.
    fn activate_card(&mut self, id: u32, serial: u32) {
        let default_index = self.stack.get(id).and_then(|n| n.actions.iter().position(|action| action.key == DEFAULT_ACTION));
        match default_index {
            Some(index) => self.invoke_action(id, index, serial),
            None => self.dismiss(id),
        }
    }

    /// Asks for an activation token first so the app may raise its window; the signals are sent
    /// once the token arrives (or at once without xdg-activation).
    fn invoke_action(&mut self, id: u32, index: usize, serial: u32) {
        let Some(n) = self.stack.get(id) else { return };
        let Some(key) = n.actions.get(index).map(|action| action.key.clone()) else { return };
        let close = !n.resident;
        let seat = self.pointer.as_ref().map(|pointer| pointer.seat.clone());
        let surface = self.window.as_ref().map(|window| window.layer.wl_surface().clone());
        match (&self.activation, seat) {
            (Some(activation), Some(seat)) => {
                let request = RequestData { app_id: None, seat_and_serial: Some((seat, serial)), surface };
                activation.request_token_with_data(&self.qh, ActionRequest { request, id, key, close });
            }
            _ => self.signal(Signal::Action { id, key, token: None, close }),
        }
        if close {
            self.stack.remove(id);
        }
        self.stack_changed();
    }
}

impl ActivationHandler for App {
    type RequestData = ActionRequest;

    fn new_token(&mut self, token: String, data: &ActionRequest) {
        self.signal(Signal::Action { id: data.id, key: data.key.clone(), token: Some(token), close: data.close });
    }
}

impl CompositorHandler for App {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, factor: i32) {
        if factor == self.scale {
            return;
        }
        self.scale = factor;
        self.icons.clear();
        self.draw();
    }
    fn transform_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: wl_output::Transform) {}
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {}
    fn surface_enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
    fn surface_leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
}

impl LayerShellHandler for App {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &LayerSurface) {
        self.window = None;
    }

    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &LayerSurface, _: LayerSurfaceConfigure, _: u32) {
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
        if capability != Capability::Pointer || self.pointer.is_some() {
            return;
        }
        let cursor_surface = self.compositor.create_surface(qh);
        let themed = self.seat_state.get_pointer_with_theme(qh, &seat, self.shm.wl_shm(), cursor_surface, ThemeSpec::System);
        self.pointer = themed.ok().map(|themed| Pointer { themed, seat, position: None, pressed: None });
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
            let position = Some((event.position.0 as f32, event.position.1 as f32));
            match event.kind {
                PointerEventKind::Enter { .. } => {
                    if let Some(pointer) = &self.pointer {
                        let _ = pointer.themed.set_cursor(connection, CursorIcon::Default);
                    }
                    self.pointer_moved(position);
                }
                PointerEventKind::Motion { .. } => self.pointer_moved(position),
                PointerEventKind::Leave { .. } => self.pointer_left(),
                PointerEventKind::Press { serial, .. } => {
                    let hover = self.hover;
                    if let Some(pointer) = self.pointer.as_mut() {
                        pointer.pressed = hover.map(|hit| (hit, serial));
                    }
                }
                PointerEventKind::Release { button, .. } => self.pointer_released(button),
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
delegate_pointer!(App);
delegate_layer!(App);
delegate_registry!(App);
delegate_activation!(App, ActionRequest);
