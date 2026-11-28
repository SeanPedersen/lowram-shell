//! Popover model, layout, hit-testing and painting. Pure of Wayland: renders to a `Pixmap`.

use crate::backends::{self, PowerAction, Snapshot};
use crate::theme::*;
use gfx::draw::{fill_rounded, stroke_rounded, with_alpha};
use gfx::{Area, Fonts, Icons, Pixmap, Weight};
use tiny_skia::Color;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Mute,
    Slider,
    Output,
    Device(usize),
    Wifi,
    Bluetooth,
    Profile,
    Settings,
    Action(usize),
    Cancel,
    Confirm,
}

pub struct Model {
    pub snapshot: Option<Snapshot>,
    pub slider_percent: f32,
    pub actions: Vec<PowerAction>,
    pub confirming: Option<usize>,
    pub hover: Option<Hit>,
    pub pressed: Option<Hit>,
    pub dragging_slider: bool,
    pub output_expanded: bool,
}

impl Model {
    pub fn new() -> Self {
        Self {
            snapshot: None,
            slider_percent: 0.0,
            actions: backends::available_power_actions(),
            confirming: None,
            hover: None,
            pressed: None,
            dragging_slider: false,
            output_expanded: false,
        }
    }

    pub fn reset_transient(&mut self) {
        self.confirming = None;
        self.hover = None;
        self.pressed = None;
        self.dragging_slider = false;
        self.output_expanded = false;
    }
}

pub struct Layout {
    pub size: (f32, f32),
    pub volume_icon: Area,
    pub slider: Area,
    pub output: Area,
    pub devices: Vec<(Hit, Area)>,
    pub wifi: Area,
    pub bluetooth: Area,
    pub profile: Area,
    pub power_row: Area,
    pub buttons: Vec<(Hit, Area)>,
}

impl Layout {
    pub fn hit_areas(&self) -> Vec<(Hit, Area)> {
        let mut areas = vec![
            (Hit::Mute, self.volume_icon),
            (Hit::Slider, self.slider),
            (Hit::Output, self.output),
            (Hit::Wifi, self.wifi),
            (Hit::Bluetooth, self.bluetooth),
            (Hit::Profile, self.profile),
        ];
        areas.extend(self.devices.iter().copied());
        areas.extend(self.buttons.iter().copied());
        areas
    }

    pub fn hit_test(&self, x: f32, y: f32) -> Option<Hit> {
        self.hit_areas().into_iter().find(|(_, area)| area.contains(x, y)).map(|(hit, _)| hit)
    }
}

fn tile_height(fonts: &Fonts) -> f32 {
    fonts.line_height(Weight::Bold, FONT_SIZE).max(TILE_MIN_CONTENT_HEIGHT) + 2.0 * TILE_PADDING_Y
}

pub fn layout(model: &Model, fonts: &Fonts) -> Layout {
    let inset = CARD_BORDER + CARD_PADDING;
    let content_w = CARD_WIDTH - 2.0 * inset;
    let mut y = inset;

    let power_row = Area::new(inset, y, content_w, ROUND_BUTTON);
    let mut hits: Vec<Hit> = match model.confirming {
        Some(_) => vec![Hit::Cancel, Hit::Confirm],
        None => std::iter::once(Hit::Settings).chain((0..model.actions.len()).map(Hit::Action)).collect(),
    };
    let mut buttons = Vec::with_capacity(hits.len());
    let mut right = inset + content_w;
    while let Some(hit) = hits.pop() {
        right -= ROUND_BUTTON;
        buttons.push((hit, Area::new(right, y, ROUND_BUTTON, ROUND_BUTTON)));
        right -= ITEM_GAP;
    }
    buttons.reverse();
    y += ROUND_BUTTON + SECTION_GAP;

    let tile_h = tile_height(fonts);
    let output = Area::new(inset, y, content_w, tile_h);
    y += tile_h + ITEM_GAP;
    let mut devices = Vec::new();
    if model.output_expanded {
        let sink_count = model.snapshot.as_ref().map_or(0, |s| s.sinks.len());
        for index in 0..sink_count {
            devices.push((Hit::Device(index), Area::new(inset, y, content_w, DEVICE_ROW_HEIGHT)));
            y += DEVICE_ROW_HEIGHT + DEVICE_LIST_GAP;
        }
        if sink_count > 0 {
            y += ITEM_GAP - DEVICE_LIST_GAP;
        }
    }

    let volume_icon = Area::new(inset, y, ROUND_BUTTON, ROUND_BUTTON);
    let slider_x = inset + ROUND_BUTTON + ITEM_GAP;
    let slider = Area::new(
        slider_x,
        y + (ROUND_BUTTON - SLIDER_HEIGHT) / 2.0,
        inset + content_w - slider_x,
        SLIDER_HEIGHT,
    );
    y += ROUND_BUTTON + ITEM_GAP;

    let tile_w = (content_w - ITEM_GAP) / 2.0;
    let wifi = Area::new(inset, y, tile_w, tile_h);
    let bluetooth = Area::new(inset + tile_w + ITEM_GAP, y, tile_w, tile_h);
    y += tile_h + ITEM_GAP;
    let profile = Area::new(inset, y, content_w, tile_h);
    y += tile_h + inset;

    Layout { size: (CARD_WIDTH, y.ceil()), volume_icon, slider, output, devices, wifi, bluetooth, profile, power_row, buttons }
}

pub fn volume_icon_name(volume: &backends::Volume) -> &'static str {
    match (volume.muted || volume.percent == 0, volume.percent) {
        (true, _) => "audio-volume-muted-symbolic",
        (_, 0..34) => "audio-volume-low-symbolic",
        (_, 34..67) => "audio-volume-medium-symbolic",
        _ => "audio-volume-high-symbolic",
    }
}

fn battery_icon_name(battery: &backends::Battery) -> String {
    let level = (battery.percent as f32 / 10.0).round() as u32 * 10;
    let suffix = if battery.charging && level < 100 { "-charging" } else { "" };
    format!("battery-level-{level}{suffix}-symbolic")
}

fn profile_label(profile: &str) -> &str {
    match profile {
        "balanced" => "Balanced",
        "performance" => "Performance",
        "power-saver" => "Power Saver",
        other => other,
    }
}

pub struct Painter<'a> {
    pub pixmap: &'a mut Pixmap,
    pub fonts: &'a Fonts,
    pub icons: &'a mut Icons,
    pub scale: f32,
}

impl Painter<'_> {
    pub fn shape(&mut self, area: Area, radius: f32, color: Color) {
        fill_rounded(self.pixmap, area.scaled(self.scale), radius * self.scale, color);
    }

    pub fn icon(&mut self, name: &str, center_x: f32, center_y: f32) {
        let size = (ICON_SIZE * self.scale).round() as u32;
        let x = (center_x * self.scale).round() as i32 - size as i32 / 2;
        let y = (center_y * self.scale).round() as i32 - size as i32 / 2;
        self.icons.draw_tinted(self.pixmap, name, x, y, size, text());
    }

    pub fn label(&mut self, weight: Weight, size: f32, x: f32, top: f32, color: Color, content: &str) {
        let px = size * self.scale;
        self.fonts.draw(self.pixmap, weight, px, x * self.scale, top * self.scale, color, content);
    }

    fn centered_label_top(&self, weight: Weight, size: f32, center_y: f32) -> f32 {
        center_y - self.fonts.line_height(weight, size) / 2.0
    }
}

fn hover_shade(model: &Model, hit: Hit, idle: Color, hover: Color) -> Color {
    if model.hover == Some(hit) { hover } else { idle }
}

fn paint_round_button(p: &mut Painter, model: &Model, hit: Hit, area: Area, icon: &str, destructive_style: bool) {
    let background = match destructive_style {
        true => hover_shade(model, hit, destructive(), destructive_hover()),
        false => hover_shade(model, hit, control_idle(), control_hover()),
    };
    p.shape(area, PILL_RADIUS, background);
    p.icon(icon, area.center_x(), area.center_y());
}

fn paint_volume(p: &mut Painter, model: &Model, layout: &Layout) {
    let volume = model.snapshot.as_ref().map(|s| s.volume.clone()).unwrap_or_default();
    paint_round_button(p, model, Hit::Mute, layout.volume_icon, volume_icon_name(&volume), false);

    let trough = layout.slider;
    p.shape(trough, PILL_RADIUS, control_idle());
    let fraction = (model.slider_percent / backends::MAX_VOLUME_PERCENT).clamp(0.0, 1.0);
    if fraction <= 0.0 {
        return;
    }
    let knob_center = SLIDER_HEIGHT / 2.0 + fraction * (trough.w - SLIDER_HEIGHT);
    p.shape(Area::new(trough.x, trough.y, knob_center, trough.h), PILL_RADIUS, slider_fill());
}

/// Single-line tile: icon + state text (`fallback` while the state is still loading).
fn paint_tile(p: &mut Painter, model: &Model, hit: Hit, area: Area, icon: &str, detail: &str, fallback: &str, on: bool, trailing: f32) {
    let background = match on {
        true => hover_shade(model, hit, accent(), accent_hover()),
        false => hover_shade(model, hit, control_idle(), control_hover()),
    };
    p.shape(area, PILL_RADIUS, background);
    p.icon(icon, area.x + TILE_PADDING_X + ICON_SIZE / 2.0, area.center_y());

    let text_x = area.x + TILE_PADDING_X + ICON_SIZE + TILE_ICON_GAP;
    let max_width = area.x + area.w - TILE_PADDING_X - trailing - text_x;
    let content = if detail.is_empty() { fallback } else { detail };
    let shown = p.fonts.ellipsize(Weight::Bold, FONT_SIZE, content, max_width);
    let top = p.centered_label_top(Weight::Bold, FONT_SIZE, area.center_y());
    p.label(Weight::Bold, FONT_SIZE, text_x, top, text(), &shown);
}

fn output_icon_name(device: &str) -> &'static str {
    let lowered = device.to_lowercase();
    match ["headphone", "headset", "buds", "airpods", "tg-"].iter().any(|hint| lowered.contains(hint)) {
        true => "audio-headphones-symbolic",
        false => "audio-speakers-symbolic",
    }
}

fn paint_output(p: &mut Painter, model: &Model, layout: &Layout) {
    let sinks = model.snapshot.as_ref().map(|s| s.sinks.as_slice()).unwrap_or_default();
    let device = sinks.iter().find(|sink| sink.is_default).map_or("No output device", |sink| sink.name.as_str());
    paint_tile(p, model, Hit::Output, layout.output, output_icon_name(device), device, "Sound Output", false, ICON_SIZE + TILE_ICON_GAP);
    let chevron = if model.output_expanded { "pan-up-symbolic" } else { "pan-down-symbolic" };
    p.icon(chevron, layout.output.x + layout.output.w - TILE_PADDING_X - ICON_SIZE / 2.0, layout.output.center_y());

    for &(hit, area) in &layout.devices {
        let Hit::Device(index) = hit else { continue };
        let Some(sink) = sinks.get(index) else { continue };
        let background = match (sink.is_default, model.hover == Some(hit)) {
            (true, _) => control_hover(),
            (false, true) => control_idle(),
            (false, false) => with_alpha(control_idle(), 0.0),
        };
        p.shape(area, DEVICE_ROW_RADIUS, background);
        p.icon(output_icon_name(&sink.name), area.x + TILE_PADDING_X + ICON_SIZE / 2.0, area.center_y());
        let text_x = area.x + TILE_PADDING_X + ICON_SIZE + TILE_ICON_GAP;
        let max_width = area.x + area.w - TILE_PADDING_X - ICON_SIZE - TILE_ICON_GAP - text_x;
        let weight = Weight::Regular;
        let shown = p.fonts.ellipsize(weight, FONT_SIZE, &sink.name, max_width);
        let top = p.centered_label_top(weight, FONT_SIZE, area.center_y());
        p.label(weight, FONT_SIZE, text_x, top, text(), &shown);
        if sink.is_default {
            p.icon("object-select-symbolic", area.x + area.w - TILE_PADDING_X - ICON_SIZE / 2.0, area.center_y());
        }
    }
}

fn paint_tiles(p: &mut Painter, model: &Model, layout: &Layout) {
    let Some(snapshot) = model.snapshot.as_ref() else {
        paint_tile(p, model, Hit::Wifi, layout.wifi, "network-wireless-symbolic", "", "Wi-Fi", false, 0.0);
        paint_tile(p, model, Hit::Bluetooth, layout.bluetooth, "bluetooth-active-symbolic", "", "Bluetooth", false, 0.0);
        paint_tile(p, model, Hit::Profile, layout.profile, "power-profile-balanced-symbolic", "", "Power Mode", false, 0.0);
        return;
    };
    let wifi_icon = if snapshot.wifi.enabled { "network-wireless-symbolic" } else { "network-wireless-disabled-symbolic" };
    paint_tile(p, model, Hit::Wifi, layout.wifi, wifi_icon, &snapshot.wifi.detail, "Wi-Fi", snapshot.wifi.enabled, 0.0);
    let bt_icon = if snapshot.bluetooth.enabled { "bluetooth-active-symbolic" } else { "bluetooth-disabled-symbolic" };
    paint_tile(p, model, Hit::Bluetooth, layout.bluetooth, bt_icon, &snapshot.bluetooth.detail, "Bluetooth", snapshot.bluetooth.enabled, 0.0);
    let profile_icon = format!("power-profile-{}-symbolic", snapshot.profile);
    let performance = snapshot.profile == "performance";
    paint_tile(p, model, Hit::Profile, layout.profile, &profile_icon, profile_label(&snapshot.profile), "Power Mode", performance, 0.0);
}

fn paint_power_row(p: &mut Painter, model: &Model, layout: &Layout) {
    let row = layout.power_row;
    match model.confirming {
        Some(index) => {
            let label = format!("{}?", model.actions[index].label);
            let top = p.centered_label_top(Weight::Bold, FONT_SIZE, row.center_y());
            p.label(Weight::Bold, FONT_SIZE, row.x, top, text(), &label);
        }
        None => {
            let battery = model.snapshot.as_ref().and_then(|s| s.battery.clone());
            if let Some(battery) = battery {
                p.icon(&battery_icon_name(&battery), row.x + ICON_SIZE / 2.0, row.center_y());
                let top = p.centered_label_top(Weight::Bold, FONT_SIZE, row.center_y());
                let x = row.x + ICON_SIZE + BATTERY_GAP;
                p.label(Weight::Bold, FONT_SIZE, x, top, text(), &format!("{}%", battery.percent));
            }
        }
    }
    for &(hit, area) in &layout.buttons {
        match hit {
            Hit::Settings => paint_round_button(p, model, hit, area, "applications-system-symbolic", false),
            Hit::Action(index) => paint_round_button(p, model, hit, area, model.actions[index].icon, false),
            Hit::Cancel => paint_round_button(p, model, hit, area, "window-close-symbolic", false),
            Hit::Confirm => {
                let confirm_icon = "object-select-symbolic";
                paint_round_button(p, model, hit, area, confirm_icon, true);
            }
            _ => {}
        }
    }
}

pub fn paint(p: &mut Painter, model: &Model, layout: &Layout) {
    p.pixmap.fill(tiny_skia::Color::TRANSPARENT);
    let card = Area::new(0.0, 0.0, layout.size.0, layout.size.1);
    p.shape(card, CARD_RADIUS, card_background());
    let border = card.inset(CARD_BORDER / 2.0).scaled(p.scale);
    stroke_rounded(p.pixmap, border, (CARD_RADIUS - CARD_BORDER / 2.0) * p.scale, CARD_BORDER * p.scale, card_border());
    paint_volume(p, model, layout);
    paint_output(p, model, layout);
    paint_tiles(p, model, layout);
    paint_power_row(p, model, layout);
}
