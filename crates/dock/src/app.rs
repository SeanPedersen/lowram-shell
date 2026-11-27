//! Wayland side: the dock surface, the hover strip, pointer input, window tracking and the event loop.
//! Exactly one of the two surfaces exists at a time: the dock while visible, else the 2px strip.

use gfx::AppIcons;
use crate::items::{self, Item};
use crate::theme::*;
use crate::toplevels::{self, Toplevel};
use crate::ui::{self, ItemView};
use crate::visibility::Visibility;
use crate::{config, desktop::DesktopIndex, launch};
use gfx::{Fonts, Pixmap};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    delegate_compositor, delegate_layer, delegate_output, delegate_pointer, delegate_registry,
    delegate_seat, delegate_shm,
    output::{OutputHandler, OutputState},
    reexports::{
        calloop::{
            EventLoop, LoopHandle,
            timer::{TimeoutAction, Timer},
        },
        calloop_wayland_source::WaylandSource,
        protocols_wlr::foreign_toplevel::v1::client::{
            zwlr_foreign_toplevel_handle_v1::{self, ZwlrForeignToplevelHandleV1},
            zwlr_foreign_toplevel_manager_v1::{self, ZwlrForeignToplevelManagerV1},
        },
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        Capability, SeatHandler, SeatState,
        pointer::{BTN_LEFT, BTN_MIDDLE, CursorIcon, PointerEvent, PointerEventKind, PointerHandler, ThemeSpec, ThemedPointer},
    },
    shell::{
        WaylandSurface,
        wlr_layer::{Anchor, KeyboardInteractivity, Layer, LayerShell, LayerShellHandler, LayerSurface, LayerSurfaceConfigure},
    },
    shm::{Shm, ShmHandler, slot::SlotPool},
};
use std::time::Duration;
use wayland_client::{
    Connection, Dispatch, QueueHandle,
    globals::{GlobalList, registry_queue_init},
    protocol::{wl_output, wl_pointer, wl_seat, wl_shm, wl_surface},
};

const BYTES_PER_PIXEL: usize = 4;
const POOL_BUFFER_COUNT: usize = 2;
const STARTUP_ROUNDTRIPS: usize = 3;
const NEARLY_TRANSPARENT_ALPHA: u8 = 1;

struct Surface {
    layer: LayerSurface,
    pool: SlotPool,
    pixmap: Pixmap,
    configured: bool,
}

struct App {
    registry_state: RegistryState,
    seat_state: SeatState,
    output_state: OutputState,
    compositor: CompositorState,
    shm: Shm,
    layer_shell: LayerShell,
    _toplevel_manager: Option<ZwlrForeignToplevelManagerV1>,
    qh: QueueHandle<App>,
    loop_handle: LoopHandle<'static, App>,
    fonts: Fonts,
    icons: AppIcons,
    index: DesktopIndex,
    favorites: Vec<Item>,
    items: Vec<Item>,
    toplevels: Vec<Toplevel>,
    visibility: Visibility,
    dock: Option<Surface>,
    hotspot: Option<Surface>,
    pointer: Option<ThemedPointer>,
    seat: Option<wl_seat::WlSeat>,
    hover: Option<usize>,
    pressed: Option<usize>,
    scale: i32,
    timer_generation: u64,
}

pub fn run() -> Result<(), String> {
    let connection = Connection::connect_to_env().map_err(|e| e.to_string())?;
    let (globals, mut event_queue) = registry_queue_init(&connection).map_err(|e| e.to_string())?;
    let qh = event_queue.handle();
    let mut event_loop: EventLoop<App> = EventLoop::try_new().map_err(|e| e.to_string())?;
    let mut app = App::new(&globals, &qh, event_loop.handle())?;
    for _ in 0..STARTUP_ROUNDTRIPS {
        event_queue.roundtrip(&mut app).map_err(|e| e.to_string())?;
    }
    app.on_toplevels_changed();
    WaylandSource::new(connection, event_queue).insert(event_loop.handle()).map_err(|e| e.to_string())?;
    loop {
        event_loop.dispatch(None, &mut app).map_err(|e| e.to_string())?;
    }
}

fn to_argb8888(source: &Pixmap, canvas: &mut [u8]) {
    for (dst, src) in canvas.chunks_exact_mut(4).zip(source.data().chunks_exact(4)) {
        dst.copy_from_slice(&[src[2], src[1], src[0], src[3]]);
    }
}

fn present(surface: &mut Surface, scale: i32) {
    let (width, height) = (surface.pixmap.width() as i32, surface.pixmap.height() as i32);
    let Ok((buffer, canvas)) = surface.pool.create_buffer(width, height, width * 4, wl_shm::Format::Argb8888) else {
        return;
    };
    to_argb8888(&surface.pixmap, canvas);
    let wl_surface = surface.layer.wl_surface();
    wl_surface.set_buffer_scale(scale);
    wl_surface.damage_buffer(0, 0, width, height);
    let _ = buffer.attach_to(wl_surface);
    surface.layer.commit();
}

impl App {
    fn new(globals: &GlobalList, qh: &QueueHandle<App>, loop_handle: LoopHandle<'static, App>) -> Result<Self, String> {
        let index = DesktopIndex::scan();
        let favorites = items::favorites_to_items(&config::favorites(), &index);
        Ok(Self {
            registry_state: RegistryState::new(globals),
            seat_state: SeatState::new(globals, qh),
            output_state: OutputState::new(globals, qh),
            compositor: CompositorState::bind(globals, qh).map_err(|e| e.to_string())?,
            shm: Shm::bind(globals, qh).map_err(|e| e.to_string())?,
            layer_shell: LayerShell::bind(globals, qh).map_err(|_| "compositor lacks wlr-layer-shell".to_owned())?,
            _toplevel_manager: globals.bind::<ZwlrForeignToplevelManagerV1, _, _>(qh, 1..=3, ()).ok(),
            qh: qh.clone(),
            loop_handle,
            fonts: Fonts::load(FONT_FAMILY).ok_or("cannot load font")?,
            icons: AppIcons::new(),
            items: items::assign_windows(&favorites, &[], &index),
            favorites,
            index,
            toplevels: Vec::new(),
            visibility: Visibility::default(),
            dock: None,
            hotspot: None,
            pointer: None,
            seat: None,
            hover: None,
            pressed: None,
            scale: 1,
            timer_generation: 0,
        })
    }

    fn after(&mut self, delay_ms: u64, action: fn(&mut App)) {
        self.timer_generation += 1;
        let generation = self.timer_generation;
        let timer = Timer::from_duration(Duration::from_millis(delay_ms));
        let _ = self.loop_handle.insert_source(timer, move |_, _, app| {
            if app.timer_generation == generation {
                action(app);
            }
            TimeoutAction::Drop
        });
    }

    fn cancel_timers(&mut self) {
        self.timer_generation += 1;
    }

    fn on_toplevels_changed(&mut self) {
        self.items = items::assign_windows(&self.favorites, &self.toplevels, &self.index);
        self.visibility.set_covered(toplevels::any_covering(&self.toplevels));
        self.sync_surfaces();
        self.resize_dock_if_needed();
        self.draw_dock();
    }

    fn hide_if_pointer_away(&mut self) {
        self.visibility.hide_if_pointer_away();
        self.sync_surfaces();
    }

    fn sync_surfaces(&mut self) {
        let want_dock = self.visibility.dock_visible();
        if want_dock && self.dock.is_none() {
            self.hotspot = None;
            self.create_dock();
        }
        if !want_dock && self.dock.is_some() {
            self.dock = None;
            self.hover = None;
            self.pressed = None;
            self.visibility.dock_hidden();
        }
        if self.dock.is_none() && self.hotspot.is_none() {
            self.create_hotspot();
        }
    }

    fn dock_logical_size(&self) -> (u32, u32) {
        let layout = ui::layout(self.items.len());
        (layout.size.0.ceil() as u32, layout.size.1.ceil() as u32)
    }

    fn create_surface(&self, layer: Layer, namespace: &str, size: (u32, u32), pixel_scale: i32) -> Option<Surface> {
        let wl_surface = self.compositor.create_surface(&self.qh);
        let layer_surface = self.layer_shell.create_layer_surface(&self.qh, wl_surface, layer, Some(namespace), None);
        layer_surface.set_anchor(Anchor::BOTTOM);
        layer_surface.set_exclusive_zone(0);
        layer_surface.set_keyboard_interactivity(KeyboardInteractivity::None);
        layer_surface.set_size(size.0, size.1);
        layer_surface.commit();
        let (width, height) = (size.0 * pixel_scale as u32, size.1 * pixel_scale as u32);
        let pool = SlotPool::new(width as usize * height as usize * BYTES_PER_PIXEL * POOL_BUFFER_COUNT, &self.shm).ok()?;
        Some(Surface { layer: layer_surface, pool, pixmap: Pixmap::new(width, height)?, configured: false })
    }

    fn create_dock(&mut self) {
        self.dock = self.create_surface(Layer::Top, "dock", self.dock_logical_size(), self.scale);
        if self.visibility_revealed_by_hover() {
            self.after(REVEAL_SAFETY_MS, App::hide_if_pointer_away);
        }
    }

    fn visibility_revealed_by_hover(&self) -> bool {
        toplevels::any_covering(&self.toplevels)
    }

    fn output_width(&self) -> u32 {
        let info = self.output_state.outputs().next().and_then(|output| self.output_state.info(&output));
        info.and_then(|info| info.logical_size).map_or(FALLBACK_OUTPUT_WIDTH, |size| size.0.max(1) as u32)
    }

    fn create_hotspot(&mut self) {
        let size = (self.output_width() * HOTSPOT_WIDTH_PERCENT / 100, HOTSPOT_HEIGHT);
        self.hotspot = self.create_surface(Layer::Top, "dock-hotspot", size, 1);
    }

    fn resize_dock_if_needed(&mut self) {
        let size = self.dock_logical_size();
        let scale = self.scale as u32;
        let Some(dock) = self.dock.as_mut() else { return };
        let (width, height) = (size.0 * scale, size.1 * scale);
        if dock.pixmap.width() == width && dock.pixmap.height() == height {
            return;
        }
        let Some(pixmap) = Pixmap::new(width, height) else { return };
        dock.pixmap = pixmap;
        dock.layer.set_size(size.0, size.1);
        dock.configured = false;
        dock.layer.commit();
    }

    fn draw_dock(&mut self) {
        let scale = self.scale;
        let icon_px = ICON_SIZE * scale as u32;
        for item in &self.items {
            if let Some(name) = item.icon_name.as_deref() {
                self.icons.ensure(name, icon_px);
            }
        }
        let Some(dock) = self.dock.as_mut().filter(|dock| dock.configured) else { return };
        let views: Vec<ItemView> = self
            .items
            .iter()
            .map(|item| ItemView {
                label: &item.name,
                icon: item.icon_name.as_deref().and_then(|name| self.icons.get(name, icon_px)),
                running: item.is_running(),
                focused: item.focused,
            })
            .collect();
        let layout = ui::layout(self.items.len());
        ui::paint(&mut dock.pixmap, &self.fonts, &layout, &views, self.hover, scale as f32);
        present(dock, scale);
    }

    fn draw_hotspot(&mut self) {
        let Some(hotspot) = self.hotspot.as_mut().filter(|surface| surface.configured) else { return };
        hotspot.pixmap.fill(tiny_skia::Color::from_rgba8(0, 0, 0, NEARLY_TRANSPARENT_ALPHA));
        present(hotspot, 1);
    }

    fn is_dock_surface(&self, surface: &wl_surface::WlSurface) -> bool {
        self.dock.as_ref().is_some_and(|dock| dock.layer.wl_surface() == surface)
    }

    fn is_hotspot_surface(&self, surface: &wl_surface::WlSurface) -> bool {
        self.hotspot.as_ref().is_some_and(|hotspot| hotspot.layer.wl_surface() == surface)
    }

    fn hover_at(&mut self, x: f32, y: f32) {
        let hover = ui::layout(self.items.len()).hit_test(x, y);
        if hover != self.hover {
            self.hover = hover;
            self.draw_dock();
        }
    }

    fn activate(&mut self, index: usize, new_instance: bool) {
        let Some(item) = self.items.get(index) else { return };
        let window = items::window_to_focus(item, &self.toplevels).filter(|_| !new_instance);
        let Some(window) = window else {
            match &item.exec {
                Some(exec) => launch::launch(exec),
                None => launch::log(&format!("no Exec to launch for: {}", item.name)),
            }
            return;
        };
        let (Some(seat), Some(toplevel)) = (&self.seat, self.toplevels.get(window)) else { return };
        if toplevel.is_minimized() {
            toplevel.handle.unset_minimized();
        }
        toplevel.handle.activate(seat);
    }
}

impl CompositorHandler for App {
    fn scale_factor_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, surface: &wl_surface::WlSurface, factor: i32) {
        if factor == self.scale || !self.is_dock_surface(surface) {
            return;
        }
        self.scale = factor;
        self.resize_dock_if_needed();
        self.draw_dock();
    }
    fn transform_changed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: wl_output::Transform) {}
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: u32) {}
    fn surface_enter(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
    fn surface_leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &wl_surface::WlSurface, _: &wl_output::WlOutput) {}
}

impl LayerShellHandler for App {
    fn closed(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface) {
        if self.dock.as_ref().is_some_and(|dock| dock.layer.wl_surface() == layer.wl_surface()) {
            self.dock = None;
        }
        if self.hotspot.as_ref().is_some_and(|hotspot| hotspot.layer.wl_surface() == layer.wl_surface()) {
            self.hotspot = None;
        }
    }

    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface, _: LayerSurfaceConfigure, _: u32) {
        let surface = layer.wl_surface();
        if self.is_dock_surface(surface) {
            if let Some(dock) = self.dock.as_mut() {
                dock.configured = true;
            }
            self.draw_dock();
        } else if self.is_hotspot_surface(surface) {
            if let Some(hotspot) = self.hotspot.as_mut() {
                hotspot.configured = true;
            }
            self.draw_hotspot();
        }
    }
}

impl SeatHandler for App {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seat_state
    }
    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, seat: wl_seat::WlSeat) {
        self.seat = Some(seat);
    }
    fn new_capability(&mut self, _: &Connection, qh: &QueueHandle<Self>, seat: wl_seat::WlSeat, capability: Capability) {
        // `new_seat` only fires for seats announced after startup, so the initial seat is captured here.
        self.seat.get_or_insert_with(|| seat.clone());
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
            let (x, y) = (event.position.0 as f32, event.position.1 as f32);
            let on_dock = self.is_dock_surface(&event.surface);
            match event.kind {
                PointerEventKind::Enter { .. } => {
                    if let Some(pointer) = &self.pointer {
                        let _ = pointer.set_cursor(connection, CursorIcon::Default);
                    }
                    if self.is_hotspot_surface(&event.surface) {
                        self.visibility.reveal();
                        self.sync_surfaces();
                    } else if on_dock {
                        self.cancel_timers();
                        self.visibility.pointer_entered_dock();
                        self.hover_at(x, y);
                    }
                }
                PointerEventKind::Leave { .. } if on_dock => {
                    self.visibility.pointer_left_dock();
                    self.hover = None;
                    self.pressed = None;
                    self.draw_dock();
                    self.after(HIDE_GRACE_MS, App::hide_if_pointer_away);
                }
                PointerEventKind::Motion { .. } if on_dock => self.hover_at(x, y),
                PointerEventKind::Press { button, .. } if on_dock && (button == BTN_LEFT || button == BTN_MIDDLE) => {
                    self.pressed = ui::layout(self.items.len()).hit_test(x, y);
                }
                PointerEventKind::Release { button, .. } if on_dock => {
                    let released_on = ui::layout(self.items.len()).hit_test(x, y);
                    let pressed = self.pressed.take();
                    let Some(index) = released_on.filter(|index| Some(*index) == pressed) else { continue };
                    match button {
                        BTN_LEFT => self.activate(index, false),
                        BTN_MIDDLE => self.activate(index, true),
                        _ => {}
                    }
                }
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

impl Dispatch<ZwlrForeignToplevelManagerV1, ()> for App {
    fn event(
        state: &mut Self,
        _: &ZwlrForeignToplevelManagerV1,
        event: zwlr_foreign_toplevel_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwlr_foreign_toplevel_manager_v1::Event::Toplevel { toplevel } = event {
            state.toplevels.push(Toplevel::new(toplevel));
        }
    }

    wayland_client::event_created_child!(App, ZwlrForeignToplevelManagerV1, [
        zwlr_foreign_toplevel_manager_v1::EVT_TOPLEVEL_OPCODE => (ZwlrForeignToplevelHandleV1, ()),
    ]);
}

impl Dispatch<ZwlrForeignToplevelHandleV1, ()> for App {
    fn event(
        state: &mut Self,
        handle: &ZwlrForeignToplevelHandleV1,
        event: zwlr_foreign_toplevel_handle_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwlr_foreign_toplevel_handle_v1::Event;
        let Some(position) = state.toplevels.iter().position(|toplevel| &toplevel.handle == handle) else { return };
        match event {
            Event::AppId { app_id } => state.toplevels[position].app_id = app_id,
            Event::State { state: packed } => state.toplevels[position].set_pending_states(&packed),
            Event::Done => {
                state.toplevels[position].commit();
                state.on_toplevels_changed();
            }
            Event::Closed => {
                handle.destroy();
                state.toplevels.remove(position);
                state.on_toplevels_changed();
            }
            _ => {}
        }
    }
}

delegate_compositor!(App);
delegate_output!(App);
delegate_shm!(App);
delegate_seat!(App);
delegate_pointer!(App);
delegate_layer!(App);
delegate_registry!(App);
