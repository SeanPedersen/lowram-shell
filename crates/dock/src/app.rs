//! Wayland side: the dock surface, the hover strip, pointer input, window tracking and the event loop.
//! Exactly one of the two surfaces exists at a time: the dock while visible, else the 2px strip.

use gfx::AppIcons;
use crate::items::{self, Item};
use crate::theme::*;
use crate::toplevels::{self, Toplevel};
use crate::ui::{self, ItemView};
use crate::menu;
use crate::visibility::Visibility;
use crate::window_list::{self, Hit, ListView, WindowRow};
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
    Connection, Dispatch, QueueHandle,
    globals::{GlobalList, registry_queue_init},
    protocol::{wl_output, wl_pointer, wl_seat, wl_shm, wl_surface},
};

const BYTES_PER_PIXEL: usize = 4;
const POOL_BUFFER_COUNT: usize = 2;
const STARTUP_ROUNDTRIPS: usize = 3;
const NEARLY_TRANSPARENT_ALPHA: u8 = 1;

/// Where a layer surface sits, as margins from the bottom (and left) output edges.
enum Placement {
    BottomCenter { bottom: i32 },
    BottomLeft { bottom: i32, left: i32 },
}

struct Surface {
    layer: LayerSurface,
    pool: SlotPool,
    pixmap: Pixmap,
    configured: bool,
}

/// Window list popup floating above the dock item `item_id`.
struct WindowList {
    surface: Surface,
    item_id: String,
    layout: window_list::Layout,
    hover: Option<Hit>,
    pressed: Option<Hit>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MenuAction {
    Pin,
    Unpin,
}

impl MenuAction {
    fn label(self) -> &'static str {
        match self {
            MenuAction::Pin => "Pin to dock",
            MenuAction::Unpin => "Unpin from dock",
        }
    }
}

/// Context menu popup floating above the dock item `item_id`.
struct ContextMenu {
    surface: Surface,
    item_id: String,
    actions: Vec<MenuAction>,
    layout: menu::Layout,
    hover: Option<usize>,
}

/// A press on a pinned item; becomes a reorder drag once the pointer travels far enough.
struct Drag {
    item_id: String,
    press_x: f32,
    active: bool,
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
    list: Option<WindowList>,
    menu: Option<ContextMenu>,
    drag: Option<Drag>,
    /// Item whose list opens when `LIST_OPEN_DELAY_MS` elapsed and it is still hovered.
    pending_list: Option<String>,
    pointer: Option<ThemedPointer>,
    seat: Option<wl_seat::WlSeat>,
    hover: Option<usize>,
    pressed: Option<usize>,
    /// Item id and release time of a click whose highlight is still fading out.
    press_fade: Option<(String, Instant)>,
    press_fade_ticking: bool,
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
            list: None,
            menu: None,
            drag: None,
            pending_list: None,
            pointer: None,
            seat: None,
            hover: None,
            pressed: None,
            press_fade: None,
            press_fade_ticking: false,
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
        // Apps installed while the dock runs need their entry for icon, launching and pinning.
        if self.index.refresh() {
            let ids: Vec<String> = self.favorites.iter().map(|favorite| favorite.id.clone()).collect();
            self.favorites = items::favorites_to_items(&ids, &self.index);
        }
        self.items = items::assign_windows(&self.favorites, &self.toplevels, &self.index);
        self.visibility.set_covered(toplevels::any_window_open(&self.toplevels));
        self.sync_surfaces();
        self.resize_dock_if_needed();
        self.draw_dock();
        self.refresh_list();
        if self.menu.as_ref().is_some_and(|menu| !self.items.iter().any(|item| item.id == menu.item_id)) {
            self.menu = None;
        }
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
            self.list = None;
            self.menu = None;
            self.drag = None;
            self.pending_list = None;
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

    fn create_surface(&self, layer: Layer, namespace: &str, size: (u32, u32), pixel_scale: i32, placement: Placement) -> Option<Surface> {
        let wl_surface = self.compositor.create_surface(&self.qh);
        let layer_surface = self.layer_shell.create_layer_surface(&self.qh, wl_surface, layer, Some(namespace), None);
        match placement {
            Placement::BottomLeft { bottom, left } => {
                layer_surface.set_anchor(Anchor::BOTTOM | Anchor::LEFT);
                layer_surface.set_margin(0, 0, bottom, left);
            }
            Placement::BottomCenter { bottom } => {
                layer_surface.set_anchor(Anchor::BOTTOM);
                layer_surface.set_margin(0, 0, bottom, 0);
            }
        }
        layer_surface.set_exclusive_zone(0);
        layer_surface.set_keyboard_interactivity(KeyboardInteractivity::None);
        layer_surface.set_size(size.0, size.1);
        layer_surface.commit();
        let (width, height) = (size.0 * pixel_scale as u32, size.1 * pixel_scale as u32);
        let pool = SlotPool::new(width as usize * height as usize * BYTES_PER_PIXEL * POOL_BUFFER_COUNT, &self.shm).ok()?;
        Some(Surface { layer: layer_surface, pool, pixmap: Pixmap::new(width, height)?, configured: false })
    }

    fn create_dock(&mut self) {
        self.dock = self.create_surface(Layer::Top, "dock", self.dock_logical_size(), self.scale, Placement::BottomCenter { bottom: DOCK_FLOAT_GAP as i32 });
        if self.visibility_revealed_by_hover() {
            self.after(REVEAL_SAFETY_MS, App::hide_if_pointer_away);
        }
    }

    fn visibility_revealed_by_hover(&self) -> bool {
        toplevels::any_window_open(&self.toplevels)
    }

    fn output_width(&self) -> u32 {
        let info = self.output_state.outputs().next().and_then(|output| self.output_state.info(&output));
        info.and_then(|info| info.logical_size).map_or(FALLBACK_OUTPUT_WIDTH, |size| size.0.max(1) as u32)
    }

    fn create_hotspot(&mut self) {
        let size = (self.output_width() * HOTSPOT_WIDTH_PERCENT / 100, HOTSPOT_HEIGHT);
        self.hotspot = self.create_surface(Layer::Top, "dock-hotspot", size, 1, Placement::BottomCenter { bottom: 0 });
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

    /// Highlight of the held tile, else of the tile whose release fade is running.
    fn press_highlight(&mut self) -> Option<(usize, f32)> {
        if let Some(index) = self.pressed {
            return Some((index, 1.0));
        }
        let (item_id, released_at) = self.press_fade.as_ref()?;
        let elapsed_ms = released_at.elapsed().as_millis() as u64;
        let index = self.items.iter().position(|item| &item.id == item_id).filter(|_| elapsed_ms < PRESS_FADE_MS);
        let Some(index) = index else {
            self.press_fade = None;
            return None;
        };
        Some((index, ui::press_intensity(elapsed_ms)))
    }

    /// Redraws every frame while a release fade is running; idle otherwise.
    fn schedule_press_fade_tick(&mut self) {
        if self.press_fade_ticking || self.press_fade.is_none() {
            return;
        }
        self.press_fade_ticking = true;
        let timer = Timer::from_duration(Duration::from_millis(PRESS_FADE_FRAME_MS));
        let _ = self.loop_handle.insert_source(timer, |_, _, app| {
            app.press_fade_ticking = false;
            app.draw_dock();
            TimeoutAction::Drop
        });
    }

    fn draw_dock(&mut self) {
        let scale = self.scale;
        let icon_px = icon_size() * scale as u32;
        for item in &self.items {
            if let Some(name) = item.icon_name.as_deref() {
                self.icons.ensure(name, icon_px);
            }
        }
        let press = self.press_highlight();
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
        let list_item = self.list.as_ref().and_then(|list| self.items.iter().position(|item| item.id == list.item_id));
        ui::paint(&mut dock.pixmap, &self.fonts, &layout, &views, self.hover.or(list_item), press, scale as f32);
        present(dock, scale);
        self.schedule_press_fade_tick();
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
        if hover == self.hover {
            return;
        }
        self.hover = hover;
        self.draw_dock();
        self.on_item_hovered(hover);
    }

    /// Hovering another item swaps the list at once; resting on a multi-window item opens it after a delay.
    /// Gaps between items keep the list so the pointer can travel up to it.
    fn on_item_hovered(&mut self, hover: Option<usize>) {
        let Some(item) = hover.and_then(|index| self.items.get(index)) else { return };
        if item.windows.len() < 2 {
            self.pending_list = None;
            self.close_list();
            return;
        }
        if self.list.as_ref().is_some_and(|list| list.item_id == item.id) {
            return;
        }
        self.pending_list = Some(item.id.clone());
        if self.list.is_some() {
            self.open_pending_list();
            return;
        }
        self.after(LIST_OPEN_DELAY_MS, App::open_pending_list);
    }

    fn hovered_item_id(&self) -> Option<&str> {
        self.hover.and_then(|index| self.items.get(index)).map(|item| item.id.as_str())
    }

    fn open_pending_list(&mut self) {
        let Some(item_id) = self.pending_list.take() else { return };
        if self.hovered_item_id() != Some(item_id.as_str()) {
            return;
        }
        self.open_list(&item_id);
    }

    fn close_list(&mut self) {
        if self.list.take().is_some() {
            self.draw_dock();
        }
    }

    /// The pointer has been outside dock and list for the close delay.
    fn pointer_gone(&mut self) {
        self.pending_list = None;
        self.close_list();
        self.menu = None;
        self.after(HIDE_GRACE_MS.saturating_sub(LIST_CLOSE_DELAY_MS), App::hide_if_pointer_away);
    }

    fn schedule_pointer_gone(&mut self) {
        self.after(LIST_CLOSE_DELAY_MS, App::pointer_gone);
    }

    /// Window titles of an item in row order.
    fn item_titles(&self, item: &Item) -> Vec<&str> {
        item.windows.iter().map(|&window| self.toplevels[window].title.as_str()).collect()
    }

    fn open_list(&mut self, item_id: &str) {
        let Some(item) = self.items.iter().find(|item| item.id == item_id) else { return };
        if item.windows.len() < 2 {
            return;
        }
        let layout = window_list::layout(&self.fonts, &self.item_titles(item));
        let size = (layout.size.0.ceil() as u32, layout.size.1.ceil() as u32);
        let Some(placement) = self.popup_placement(item_id, size.0) else { return };
        let Some(surface) = self.create_surface(Layer::Top, "dock-windows", size, self.scale, placement) else {
            return;
        };
        self.list = Some(WindowList { surface, item_id: item_id.to_owned(), layout, hover: None, pressed: None });
        self.draw_dock();
    }

    /// A popup of `width` centered above the item, kept on screen.
    fn popup_placement(&self, item_id: &str, width: u32) -> Option<Placement> {
        let dock_layout = ui::layout(self.items.len());
        let position = self.items.iter().position(|candidate| candidate.id == item_id)?;
        let dock_left = (self.output_width() as f32 - dock_layout.size.0) / 2.0;
        let item_center = dock_left + dock_layout.items[position].center_x();
        let max_left = (self.output_width() as f32 - width as f32 - LIST_EDGE_MARGIN).max(LIST_EDGE_MARGIN);
        let left = (item_center - width as f32 / 2.0).clamp(LIST_EDGE_MARGIN, max_left);
        let bottom = DOCK_FLOAT_GAP + dock_layout.size.1 + LIST_GAP_ABOVE_DOCK;
        Some(Placement::BottomLeft { bottom: bottom as i32, left: left as i32 })
    }

    /// Keeps an open list in sync with window changes (titles, focus, closed windows).
    fn refresh_list(&mut self) {
        let Some(item_id) = self.list.as_ref().map(|list| list.item_id.clone()) else { return };
        let Some(item) = self.items.iter().find(|item| item.id == item_id).filter(|item| item.windows.len() >= 2) else {
            self.close_list();
            return;
        };
        let layout = window_list::layout(&self.fonts, &self.item_titles(item));
        let same_size = self.list.as_ref().is_some_and(|list| list.layout.size == layout.size);
        if same_size {
            self.draw_list();
            return;
        }
        self.list = None;
        self.open_list(&item_id);
    }

    fn draw_list(&mut self) {
        let scale = self.scale;
        let icon_px = ROW_ICON_SIZE * scale as u32;
        let Some(list) = self.list.as_ref() else { return };
        let Some(item) = self.items.iter().find(|item| item.id == list.item_id) else { return };
        if let Some(name) = item.icon_name.as_deref() {
            self.icons.ensure(name, icon_px);
        }
        let Some(list) = self.list.as_mut().filter(|list| list.surface.configured) else { return };
        let rows: Vec<WindowRow> = item
            .windows
            .iter()
            .map(|&window| {
                let toplevel = &self.toplevels[window];
                WindowRow { title: &toplevel.title, focused: toplevel.is_activated(), minimized: toplevel.is_minimized() }
            })
            .collect();
        let icon = item.icon_name.as_deref().and_then(|name| self.icons.get(name, icon_px));
        let view = ListView { app_name: &item.name, icon, rows: &rows };
        window_list::paint(&mut list.surface.pixmap, &self.fonts, &list.layout, &view, list.hover, scale as f32);
        present(&mut list.surface, scale);
    }

    fn is_list_surface(&self, surface: &wl_surface::WlSurface) -> bool {
        self.list.as_ref().is_some_and(|list| list.surface.layer.wl_surface() == surface)
    }

    fn window_of_row(&self, row: usize) -> Option<usize> {
        let list = self.list.as_ref()?;
        let item = self.items.iter().find(|item| item.id == list.item_id)?;
        item.windows.get(row).copied()
    }

    fn focus_window(&mut self, window: usize) {
        let (Some(seat), Some(toplevel)) = (&self.seat, self.toplevels.get(window)) else { return };
        if toplevel.is_minimized() {
            toplevel.handle.unset_minimized();
        }
        toplevel.handle.activate(seat);
        // Switching between windows keeps `covered` true, so no transition would hide the revealed dock.
        self.visibility.dismiss();
        self.sync_surfaces();
    }

    fn list_pointer(&mut self, connection: &Connection, event: &PointerEvent) {
        let (x, y) = (event.position.0 as f32, event.position.1 as f32);
        match event.kind {
            PointerEventKind::Enter { .. } => {
                if let Some(pointer) = &self.pointer {
                    let _ = pointer.set_cursor(connection, CursorIcon::Default);
                }
                self.cancel_timers();
                self.visibility.pointer_entered_dock();
            }
            PointerEventKind::Leave { .. } => {
                self.visibility.pointer_left_dock();
                if let Some(list) = self.list.as_mut() {
                    list.hover = None;
                    list.pressed = None;
                }
                self.draw_list();
                self.schedule_pointer_gone();
            }
            PointerEventKind::Motion { .. } => {
                let Some(list) = self.list.as_mut() else { return };
                let hover = window_list::hit_test(&list.layout, x, y);
                if hover != list.hover {
                    list.hover = hover;
                    self.draw_list();
                }
            }
            PointerEventKind::Press { button, .. } if button == BTN_LEFT || button == BTN_MIDDLE => {
                let Some(list) = self.list.as_mut() else { return };
                list.pressed = window_list::hit_test(&list.layout, x, y);
            }
            PointerEventKind::Release { button, .. } => self.list_release(button, x, y),
            _ => {}
        }
    }

    /// Left click focuses, middle click or the × closes the window.
    fn list_release(&mut self, button: u32, x: f32, y: f32) {
        let Some(list) = self.list.as_mut() else { return };
        let released_on = window_list::hit_test(&list.layout, x, y);
        let pressed = list.pressed.take();
        let Some(hit) = released_on.filter(|hit| Some(*hit) == pressed) else { return };
        match (hit, button) {
            (Hit::Window(row), BTN_LEFT) => {
                if let Some(window) = self.window_of_row(row) {
                    self.focus_window(window);
                }
                self.close_list();
            }
            (Hit::Close(row), BTN_LEFT) | (Hit::Window(row), BTN_MIDDLE) => {
                if let Some(toplevel) = self.window_of_row(row).and_then(|window| self.toplevels.get(window)) {
                    toplevel.handle.close();
                }
            }
            _ => {}
        }
    }

    fn open_menu(&mut self, index: usize) {
        let Some(item) = self.items.get(index) else { return };
        let action = if item.pinned { MenuAction::Unpin } else { MenuAction::Pin };
        if action == MenuAction::Pin && !item.can_pin() {
            return;
        }
        let item_id = item.id.clone();
        self.pending_list = None;
        self.close_list();
        let actions = vec![action];
        let labels: Vec<&str> = actions.iter().map(|action| action.label()).collect();
        let layout = menu::layout(&self.fonts, &labels);
        let size = (layout.size.0.ceil() as u32, layout.size.1.ceil() as u32);
        let Some(placement) = self.popup_placement(&item_id, size.0) else { return };
        let Some(surface) = self.create_surface(Layer::Top, "dock-menu", size, self.scale, placement) else { return };
        self.menu = Some(ContextMenu { surface, item_id, actions, layout, hover: None });
    }

    fn draw_menu(&mut self) {
        let scale = self.scale;
        let Some(menu) = self.menu.as_mut().filter(|menu| menu.surface.configured) else { return };
        let labels: Vec<&str> = menu.actions.iter().map(|action| action.label()).collect();
        menu::paint(&mut menu.surface.pixmap, &self.fonts, &menu.layout, &labels, menu.hover, scale as f32);
        present(&mut menu.surface, scale);
    }

    fn is_menu_surface(&self, surface: &wl_surface::WlSurface) -> bool {
        self.menu.as_ref().is_some_and(|menu| menu.surface.layer.wl_surface() == surface)
    }

    fn menu_pointer(&mut self, connection: &Connection, event: &PointerEvent) {
        let (x, y) = (event.position.0 as f32, event.position.1 as f32);
        match event.kind {
            PointerEventKind::Enter { .. } => {
                if let Some(pointer) = &self.pointer {
                    let _ = pointer.set_cursor(connection, CursorIcon::Default);
                }
                self.cancel_timers();
                self.visibility.pointer_entered_dock();
            }
            PointerEventKind::Leave { .. } => {
                self.visibility.pointer_left_dock();
                if let Some(menu) = self.menu.as_mut() {
                    menu.hover = None;
                }
                self.draw_menu();
                self.schedule_pointer_gone();
            }
            PointerEventKind::Motion { .. } => {
                let Some(menu) = self.menu.as_mut() else { return };
                let hover = menu::hit_test(&menu.layout, x, y);
                if hover != menu.hover {
                    menu.hover = hover;
                    self.draw_menu();
                }
            }
            PointerEventKind::Release { button, .. } if button == BTN_LEFT => {
                let Some(menu) = self.menu.as_ref() else { return };
                let Some(row) = menu::hit_test(&menu.layout, x, y) else { return };
                let (action, item_id) = (menu.actions[row], menu.item_id.clone());
                self.menu = None;
                self.apply_action(action, &item_id);
            }
            _ => {}
        }
    }

    fn apply_action(&mut self, action: MenuAction, item_id: &str) {
        match action {
            MenuAction::Pin => {
                let Some(favorite) = self.items.iter().find(|item| item.id == item_id).map(Item::as_favorite) else { return };
                if self.favorites.iter().any(|existing| existing.id == favorite.id) {
                    return;
                }
                self.favorites.push(favorite);
            }
            MenuAction::Unpin => self.favorites.retain(|favorite| favorite.id != item_id),
        }
        self.save_favorites();
        self.hover = None;
        self.on_toplevels_changed();
    }

    fn save_favorites(&self) {
        let ids: Vec<&str> = self.favorites.iter().map(|favorite| favorite.id.as_str()).collect();
        if let Err(error) = config::save_favorites(&ids) {
            launch::log(&format!("cannot save favorites: {error}"));
        }
    }

    fn begin_press(&mut self, index: usize, x: f32) {
        self.pressed = Some(index);
        self.drag = self.items.get(index).filter(|item| item.pinned).map(|item| Drag {
            item_id: item.id.clone(),
            press_x: x,
            active: false,
        });
    }

    /// Moves the pressed pinned item to the slot under the pointer; true while a drag is active.
    fn drag_to(&mut self, x: f32) -> bool {
        let Some(drag) = self.drag.as_mut() else { return false };
        if !drag.active && (x - drag.press_x).abs() < DRAG_THRESHOLD_PX {
            return false;
        }
        drag.active = true;
        let item_id = drag.item_id.clone();
        self.pressed = None;
        self.pending_list = None;
        self.close_list();
        self.menu = None;
        let Some(from) = self.favorites.iter().position(|favorite| favorite.id == item_id) else { return true };
        let to = ui::slot_at(x, self.favorites.len());
        self.hover = Some(to);
        if from != to {
            let favorite = self.favorites.remove(from);
            self.favorites.insert(to, favorite);
            self.items = items::assign_windows(&self.favorites, &self.toplevels, &self.index);
        }
        self.draw_dock();
        true
    }

    /// Ends a press; true when it was a reorder drag (saved, and not a click).
    fn finish_drag(&mut self) -> bool {
        if !self.drag.take().is_some_and(|drag| drag.active) {
            return false;
        }
        self.save_favorites();
        self.pressed = None;
        true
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
        self.focus_window(window);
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
        if self.is_list_surface(layer.wl_surface()) {
            self.list = None;
        }
        if self.is_menu_surface(layer.wl_surface()) {
            self.menu = None;
        }
    }

    fn configure(&mut self, _: &Connection, _: &QueueHandle<Self>, layer: &LayerSurface, _: LayerSurfaceConfigure, _: u32) {
        let surface = layer.wl_surface();
        if self.is_dock_surface(surface) {
            if let Some(dock) = self.dock.as_mut() {
                dock.configured = true;
            }
            self.draw_dock();
        } else if self.is_list_surface(surface) {
            if let Some(list) = self.list.as_mut() {
                list.surface.configured = true;
            }
            self.draw_list();
        } else if self.is_menu_surface(surface) {
            if let Some(menu) = self.menu.as_mut() {
                menu.surface.configured = true;
            }
            self.draw_menu();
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
            if self.is_list_surface(&event.surface) {
                self.list_pointer(connection, event);
                continue;
            }
            if self.is_menu_surface(&event.surface) {
                self.menu_pointer(connection, event);
                continue;
            }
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
                    self.finish_drag();
                    self.hover = None;
                    self.pressed = None;
                    self.draw_dock();
                    self.schedule_pointer_gone();
                }
                PointerEventKind::Motion { .. } if on_dock => {
                    if !self.drag_to(x) {
                        self.hover_at(x, y);
                    }
                }
                PointerEventKind::Press { button, .. } if on_dock && (button == BTN_LEFT || button == BTN_MIDDLE) => {
                    self.menu = None;
                    match ui::layout(self.items.len()).hit_test(x, y) {
                        Some(index) if button == BTN_LEFT => self.begin_press(index, x),
                        hit => {
                            self.pressed = hit;
                            self.drag = None;
                        }
                    }
                    self.press_fade = None;
                    self.draw_dock();
                }
                PointerEventKind::Release { button, .. } if on_dock => {
                    if button == BTN_LEFT && self.finish_drag() {
                        continue;
                    }
                    self.drag = None;
                    if button == BTN_RIGHT {
                        if let Some(index) = ui::layout(self.items.len()).hit_test(x, y) {
                            self.open_menu(index);
                        }
                        continue;
                    }
                    let released_on = ui::layout(self.items.len()).hit_test(x, y);
                    let pressed = self.pressed.take();
                    let clicked = released_on.filter(|index| Some(*index) == pressed);
                    self.press_fade = clicked.and_then(|index| self.items.get(index)).map(|item| (item.id.clone(), Instant::now()));
                    self.draw_dock();
                    let Some(index) = clicked else { continue };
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
            Event::Title { title } => state.toplevels[position].title = title,
            Event::State { state: packed } => state.toplevels[position].set_pending_states(&packed),
            Event::Done => {
                // A new window may belong to an updated app; later commits (title, focus) skip the check.
                if !state.toplevels[position].done {
                    state.icons.revalidate();
                }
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
