//! Wayland side: a centred card (exclusive keyboard focus) above a dimmed backdrop per output.
//! Runs until the user authenticated or cancelled, or the request was withdrawn.

use crate::helper::{Attempt, Event as HelperEvent, Outcome};
use crate::model::{Command, Control, Key, Model, Request};
use crate::render;
use crate::theme::DIM_PIXEL;
use crate::ui::{self, Painter};
use gfx::{Fonts, Icons, Pixmap};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    delegate_compositor, delegate_keyboard, delegate_layer, delegate_output, delegate_pointer, delegate_registry, delegate_seat,
    delegate_shm,
    output::{OutputHandler, OutputState},
    reexports::{
        calloop::{
            EventLoop, LoopHandle,
            channel::{self, Event as ChannelEvent, Sender},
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
    shm::{
        Shm, ShmHandler,
        slot::{Buffer, SlotPool},
    },
};
use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle,
    globals::registry_queue_init,
    protocol::{wl_keyboard, wl_output, wl_pointer, wl_seat, wl_shm, wl_surface},
};
use wayland_protocols::wp::viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter};

const BYTES_PER_PIXEL: usize = 4;
const POOL_BUFFER_COUNT: usize = 2;
const CARD_NAMESPACE: &str = "polkit-dialog";
const BACKDROP_NAMESPACE: &str = "polkit-dialog-backdrop";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Authorized,
    Cancelled,
}

/// One dark pixel stretched over an output, so dimming costs no screen-sized buffer.
struct Backdrop {
    layer: LayerSurface,
    viewport: WpViewport,
    _pool: SlotPool,
    pixel: Buffer,
}

impl Drop for Backdrop {
    fn drop(&mut self) {
        self.viewport.destroy();
    }
}

struct Card {
    layer: LayerSurface,
    pool: SlotPool,
    pixmap: Pixmap,
    configured: bool,
}

struct Dialog {
    model: Model,
    attempt: Option<Attempt>,
    pressed: Option<Control>,
    card: Card,
    backdrops: Vec<Backdrop>,
}

/// Helper events carry the number of their attempt, so a cancelled one cannot affect the next.
type AttemptEvent = (u64, HelperEvent);

struct App {
    registry_state: RegistryState,
    seat_state: SeatState,
    output_state: OutputState,
    compositor: CompositorState,
    shm: Shm,
    layer_shell: LayerShell,
    viewporter: Option<WpViewporter>,
    qh: QueueHandle<App>,
    loop_handle: LoopHandle<'static, App>,
    fonts: Fonts,
    icons: Icons,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    pointer: Option<ThemedPointer>,
    modifiers: Modifiers,
    scale: i32,
    dialog: Option<Dialog>,
    helper_events: Sender<AttemptEvent>,
    attempt_number: u64,
    verdict: Option<Verdict>,
}

/// Shows the dialog; `withdrawn` blocks (on its own thread) until the request is taken back.
pub fn run(request: Request, withdrawn: impl FnOnce() + Send + 'static) -> Result<Verdict, String> {
    let connection = Connection::connect_to_env().map_err(|e| e.to_string())?;
    let (globals, mut event_queue) = registry_queue_init(&connection).map_err(|e| e.to_string())?;
    let qh = event_queue.handle();
    let mut event_loop: EventLoop<App> = EventLoop::try_new().map_err(|e| e.to_string())?;
    let loop_handle = event_loop.handle();

    let (withdrawals, withdrawal_receiver) = channel::channel();
    let (helper_events, helper_receiver) = channel::channel();
    loop_handle
        .insert_source(withdrawal_receiver, |event, _, app: &mut App| {
            if let ChannelEvent::Msg(()) = event {
                app.verdict = Some(Verdict::Cancelled);
            }
        })
        .map_err(|e| e.to_string())?;
    loop_handle
        .insert_source(helper_receiver, |event, _, app: &mut App| {
            if let ChannelEvent::Msg(event) = event {
                app.on_helper_event(event);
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
        viewporter: globals.bind(&qh, 1..=1, ()).ok(),
        qh,
        loop_handle: loop_handle.clone(),
        fonts: render::load_fonts()?,
        icons: render::load_icons(),
        keyboard: None,
        pointer: None,
        modifiers: Modifiers::default(),
        scale: 1,
        dialog: None,
        helper_events,
        attempt_number: 0,
        verdict: None,
    };
    // Learns the outputs, which each get a backdrop.
    event_queue.roundtrip(&mut app).map_err(|e| e.to_string())?;
    app.open(request)?;
    WaylandSource::new(connection, event_queue).insert(loop_handle).map_err(|e| e.to_string())?;
    let watch = move || {
        withdrawn();
        let _ = withdrawals.send(());
    };
    std::thread::Builder::new().name("withdrawal".to_owned()).spawn(watch).map_err(|e| e.to_string())?;
    loop {
        event_loop.dispatch(None, &mut app).map_err(|e| e.to_string())?;
        if let Some(verdict) = app.verdict {
            return Ok(verdict);
        }
    }
}

/// Copies the pixmap (RGBA) into a fresh shm buffer (BGRA) and commits it.
fn present(card: &mut Card, scale: i32) {
    let (width, height) = (card.pixmap.width() as i32, card.pixmap.height() as i32);
    let stride = width * BYTES_PER_PIXEL as i32;
    let Ok((buffer, canvas)) = card.pool.create_buffer(width, height, stride, wl_shm::Format::Argb8888) else { return };
    for (dst, src) in canvas.chunks_exact_mut(BYTES_PER_PIXEL).zip(card.pixmap.data().chunks_exact(BYTES_PER_PIXEL)) {
        dst.copy_from_slice(&[src[2], src[1], src[0], src[3]]);
    }
    let surface = card.layer.wl_surface();
    surface.set_buffer_scale(scale);
    surface.damage_buffer(0, 0, width, height);
    let _ = buffer.attach_to(surface);
    card.layer.commit();
}

impl App {
    fn on_helper_event(&mut self, (number, event): AttemptEvent) {
        let Some(dialog) = self.dialog.as_mut() else { return };
        if number != self.attempt_number || dialog.attempt.is_none() {
            return;
        }
        match event {
            HelperEvent::Prompt { label, echo } => dialog.model.ask(label, echo),
            HelperEvent::Message(message) => dialog.model.show_message(message),
            HelperEvent::Finished(Outcome::Authorized) => return self.verdict = Some(Verdict::Authorized),
            HelperEvent::Finished(outcome) => {
                dialog.attempt = None;
                dialog.model.fail(match outcome {
                    Outcome::Broken(reason) => Some(reason),
                    _ => None,
                });
            }
        }
        self.draw();
    }

    fn open(&mut self, request: Request) -> Result<(), String> {
        let model = Model::new(request, self.modifiers.caps_lock);
        // The card is created last, so it stacks above the backdrops.
        let backdrops = self.output_state.outputs().filter_map(|output| self.create_backdrop(&output)).collect();
        let card = self.create_card(&model).ok_or("cannot allocate the dialog buffers")?;
        self.dialog = Some(Dialog { model, attempt: None, pressed: None, card, backdrops });
        Ok(())
    }

    fn create_backdrop(&self, output: &wl_output::WlOutput) -> Option<Backdrop> {
        let mut pool = SlotPool::new(BYTES_PER_PIXEL, &self.shm).ok()?;
        let (pixel, canvas) = pool.create_buffer(1, 1, BYTES_PER_PIXEL as i32, wl_shm::Format::Argb8888).ok()?;
        canvas[..BYTES_PER_PIXEL].copy_from_slice(&DIM_PIXEL);
        let viewporter = self.viewporter.as_ref()?;
        let surface = self.compositor.create_surface(&self.qh);
        let viewport = viewporter.get_viewport(&surface, &self.qh, ());
        let layer = self.layer_shell.create_layer_surface(&self.qh, surface, Layer::Overlay, Some(BACKDROP_NAMESPACE), Some(output));
        layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
        layer.set_exclusive_zone(-1);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        layer.set_size(0, 0);
        layer.commit();
        Some(Backdrop { layer, viewport, _pool: pool, pixel })
    }

    fn create_card(&self, model: &Model) -> Option<Card> {
        let layout = ui::layout(model, &self.fonts);
        let (width, height) = (layout.size.0 as u32, layout.size.1 as u32);
        let surface = self.compositor.create_surface(&self.qh);
        let layer = self.layer_shell.create_layer_surface(&self.qh, surface, Layer::Overlay, Some(CARD_NAMESPACE), None);
        layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
        layer.set_size(width, height);
        layer.commit();
        let scale = self.scale as u32;
        let buffer_bytes = (width * height * scale * scale) as usize * BYTES_PER_PIXEL;
        let pool = SlotPool::new(buffer_bytes * POOL_BUFFER_COUNT, &self.shm).ok()?;
        let pixmap = Pixmap::new(width * scale, height * scale)?;
        Some(Card { layer, pool, pixmap, configured: false })
    }

    fn draw(&mut self) {
        let Some(Dialog { model, card, .. }) = self.dialog.as_mut() else { return };
        if !card.configured {
            return;
        }
        let layout = ui::layout(model, &self.fonts);
        let scale = self.scale as u32;
        let (width, height) = (layout.size.0 as u32, layout.size.1 as u32);
        if (card.pixmap.width(), card.pixmap.height()) != (width * scale, height * scale) {
            let Some(pixmap) = Pixmap::new(width * scale, height * scale) else { return };
            card.pixmap = pixmap;
            card.layer.set_size(width, height);
        }
        let mut painter = Painter { pixmap: &mut card.pixmap, fonts: &self.fonts, icons: &mut self.icons, scale: self.scale as f32 };
        ui::paint(&mut painter, model, &layout);
        present(card, self.scale);
    }

    fn execute(&mut self, command: Option<Command>) {
        match command {
            Some(Command::Cancel) => self.verdict = Some(Verdict::Cancelled),
            Some(Command::Submit(secret)) => {
                self.submit(secret);
                self.draw();
            }
            None => self.draw(),
        }
    }

    /// Answers the running attempt's question, or starts a new attempt.
    fn submit(&mut self, secret: auth_ui::Secret) {
        let Some(dialog) = self.dialog.as_mut() else { return };
        if let Some(attempt) = &dialog.attempt {
            return attempt.answer(secret);
        }
        self.attempt_number += 1;
        let number = self.attempt_number;
        let events = self.helper_events.clone();
        let report = move |event| {
            let _ = events.send((number, event));
        };
        let Request { user, cookie, .. } = &dialog.model.request;
        match Attempt::start(user, cookie, secret, report) {
            Ok(attempt) => dialog.attempt = Some(attempt),
            Err(error) => dialog.model.fail(Some(format!("Cannot reach polkit's authentication helper: {error}"))),
        }
    }

    fn handle_key(&mut self, event: &KeyEvent) {
        let Some(dialog) = self.dialog.as_mut() else { return };
        let key = match event.keysym {
            Keysym::Return | Keysym::KP_Enter => Key::Enter,
            Keysym::Escape => Key::Escape,
            Keysym::BackSpace if self.modifiers.ctrl => Key::ClearField,
            Keysym::BackSpace => Key::Backspace,
            Keysym::u if self.modifiers.ctrl => Key::ClearField,
            Keysym::Tab if self.modifiers.shift => Key::BackTab,
            Keysym::Tab => Key::Tab,
            Keysym::ISO_Left_Tab => Key::BackTab,
            _ if self.modifiers.ctrl || self.modifiers.alt || self.modifiers.logo => return,
            _ => match event.utf8.as_deref() {
                Some(text) if !text.is_empty() => Key::Text(text),
                _ => return,
            },
        };
        let command = dialog.model.key(key);
        self.execute(command);
    }

    fn handle_pointer(&mut self, event: &PointerEvent) {
        let Some(dialog) = self.dialog.as_mut() else { return };
        if dialog.card.layer.wl_surface() != &event.surface {
            return;
        }
        let (x, y) = (event.position.0 as f32, event.position.1 as f32);
        let hit = match event.kind {
            PointerEventKind::Leave { .. } => None,
            _ => ui::layout(&dialog.model, &self.fonts).hit_test(x, y),
        };
        match event.kind {
            PointerEventKind::Press { button: BTN_LEFT, .. } => dialog.pressed = hit,
            PointerEventKind::Release { button: BTN_LEFT, .. } => {
                let pressed = dialog.pressed.take();
                if let Some(control) = hit.filter(|control| pressed == Some(*control)) {
                    let command = dialog.model.activate(control);
                    self.execute(command);
                }
            }
            _ if dialog.model.hover != hit => {
                dialog.model.hover = hit;
                self.draw();
            }
            _ => {}
        }
    }
}

impl CompositorHandler for App {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, surface: &wl_surface::WlSurface, factor: i32) {
        // Backdrops on other outputs report their own scale; only the card's matters.
        let is_card = self.dialog.as_ref().is_some_and(|dialog| dialog.card.layer.wl_surface() == surface);
        if !is_card || factor == self.scale {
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
    /// The output went away; without the card the request cannot be answered any more.
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        let Some(dialog) = self.dialog.as_mut() else { return };
        if dialog.card.layer.wl_surface() == layer.wl_surface() {
            return self.verdict = Some(Verdict::Cancelled);
        }
        dialog.backdrops.retain(|backdrop| backdrop.layer.wl_surface() != layer.wl_surface());
    }

    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface, configure: LayerSurfaceConfigure, _: u32) {
        let Some(dialog) = self.dialog.as_mut() else { return };
        if dialog.card.layer.wl_surface() == layer.wl_surface() {
            dialog.card.configured = true;
            return self.draw();
        }
        let Some(backdrop) = dialog.backdrops.iter().find(|backdrop| backdrop.layer.wl_surface() == layer.wl_surface()) else { return };
        let (width, height) = configure.new_size;
        if width == 0 || height == 0 {
            return;
        }
        backdrop.viewport.set_destination(width as i32, height as i32);
        let surface = layer.wl_surface();
        surface.damage_buffer(0, 0, 1, 1);
        let _ = backdrop.pixel.attach_to(surface);
        layer.commit();
    }
}

impl SeatHandler for App {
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

impl KeyboardHandler for App {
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
        let Some(dialog) = self.dialog.as_mut() else { return };
        if dialog.model.caps_lock != modifiers.caps_lock {
            dialog.model.caps_lock = modifiers.caps_lock;
            self.draw();
        }
    }
}

impl PointerHandler for App {
    fn pointer_frame(&mut self, connection: &Connection, _: &QueueHandle<Self>, _: &wl_pointer::WlPointer, events: &[PointerEvent]) {
        for event in events {
            if matches!(event.kind, PointerEventKind::Enter { .. })
                && let Some(pointer) = &self.pointer
            {
                let _ = pointer.set_cursor(connection, CursorIcon::Default);
            }
            self.handle_pointer(event);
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

impl Dispatch<WpViewporter, ()> for App {
    fn event(_: &mut Self, _: &WpViewporter, _: <WpViewporter as Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<WpViewport, ()> for App {
    fn event(_: &mut Self, _: &WpViewport, _: <WpViewport as Proxy>::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

delegate_compositor!(App);
delegate_output!(App);
delegate_shm!(App);
delegate_seat!(App);
delegate_keyboard!(App);
delegate_pointer!(App);
delegate_layer!(App);
delegate_registry!(App);
