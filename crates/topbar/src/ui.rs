//! Pure layout, painting and hit-testing of the bar: custom text left, clock and date centered on
//! the screen (independent of the text width), power button right.

use crate::clock::ClockText;
use crate::status::{self, Battery, Bluetooth, Status};
use crate::theme::*;
use gfx::draw::{Area, fill_rounded};
use gfx::{Fonts, Icons, Pixmap, Weight};

pub struct Content<'a> {
    pub text: &'a str,
    pub clock: &'a ClockText,
    pub status: &'a Status,
    /// One entry per tray slot, `None` while the icon cannot be rendered.
    pub tray: &'a [Option<Pixmap>],
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Target {
    Clock,
    Power,
    Tray(usize),
}

pub struct Layout {
    pub clock: Area,
    pub text_x: f32,
    pub text_max_width: f32,
    pub time_x: f32,
    pub date_x: f32,
    pub power: Area,
    /// Click target of the power button: extends to the right screen edge and the full bar height.
    pub power_hit: Area,
    /// Left edges of the power button contents (`None` when that part is not shown).
    pub bluetooth_x: Option<f32>,
    pub wifi_x: Option<f32>,
    pub battery_x: Option<f32>,
    pub battery_text_x: f32,
    pub power_icon_x: f32,
    /// Tray slots from left to right.
    pub tray: Vec<Area>,
}

pub fn layout(width: f32, fonts: &Fonts, clock: &ClockText, status: &Status, tray_count: usize) -> Layout {
    let time_width = fonts.measure(Weight::Bold, CLOCK_SIZE, &clock.time);
    let date_width = fonts.measure(Weight::Regular, CLOCK_SIZE, &clock.date);
    let block_width = time_width + CLOCK_PART_GAP + date_width;
    let time_x = (width - block_width) / 2.0;
    let power_y = (BAR_HEIGHT as f32 - POWER_BUTTON_SIZE) / 2.0;
    let icon = STATUS_ICON_SIZE as f32;
    let battery_text_width = status.battery.map_or(0.0, |b| fonts.measure(Weight::Bold, STATUS_TEXT_SIZE, &battery_label(b)));
    let bluetooth_width = status::bluetooth_icon_name(status.bluetooth).map_or(0.0, |_| icon + POWER_ITEM_GAP);
    let wifi_width = status::wifi_icon_name(status.wifi).map_or(0.0, |_| icon + POWER_ITEM_GAP);
    let battery_width = status.battery.map_or(0.0, |_| icon + STATUS_ICON_GAP + battery_text_width + POWER_ITEM_GAP);
    let power_width = (2.0 * POWER_BUTTON_PADDING_X + bluetooth_width + wifi_width + battery_width + POWER_ICON_SIZE as f32).max(POWER_BUTTON_SIZE);
    let power_x = width - POWER_BUTTON_RIGHT_MARGIN - power_width;
    let content_x = power_x + POWER_BUTTON_PADDING_X;
    let wifi_x = content_x + bluetooth_width;
    let battery_x = wifi_x + wifi_width;
    let slot_y = (BAR_HEIGHT as f32 - TRAY_SLOT_SIZE) / 2.0;
    let slot_pitch = TRAY_SLOT_SIZE + TRAY_SLOT_GAP;
    let tray: Vec<Area> = (0..tray_count)
        .map(|index| Area::new(power_x - TRAY_SLOT_GAP - (tray_count - index) as f32 * slot_pitch + TRAY_SLOT_GAP, slot_y, TRAY_SLOT_SIZE, TRAY_SLOT_SIZE))
        .collect();
    Layout {
        clock: Area::new(time_x - CLOCK_HOVER_PADDING_X, 0.0, block_width + 2.0 * CLOCK_HOVER_PADDING_X, BAR_HEIGHT as f32),
        text_x: TEXT_LEFT_PADDING,
        text_max_width: (time_x - TEXT_CLOCK_MARGIN - TEXT_LEFT_PADDING).max(0.0),
        time_x,
        date_x: time_x + time_width + CLOCK_PART_GAP,
        power: Area::new(power_x, power_y, power_width, POWER_BUTTON_SIZE),
        power_hit: Area::new(power_x, 0.0, width - power_x, BAR_HEIGHT as f32),
        bluetooth_x: (bluetooth_width > 0.0).then_some(content_x),
        wifi_x: (wifi_width > 0.0).then_some(wifi_x),
        battery_x: (battery_width > 0.0).then_some(battery_x),
        battery_text_x: battery_x + icon + STATUS_ICON_GAP,
        power_icon_x: power_x + power_width - POWER_BUTTON_PADDING_X - POWER_ICON_SIZE as f32,
        tray,
    }
}

impl Layout {
    pub fn hit_test(&self, x: f32, y: f32) -> Option<Target> {
        if self.power_hit.contains(x, y) {
            return Some(Target::Power);
        }
        if let Some(index) = self.tray.iter().position(|slot| slot.contains(x, y)) {
            return Some(Target::Tray(index));
        }
        self.clock.contains(x, y).then_some(Target::Clock)
    }
}

fn battery_label(battery: Battery) -> String {
    format!("{}%", battery.percent)
}

fn centered_top(fonts: &Fonts, weight: Weight, size: f32) -> f32 {
    (BAR_HEIGHT as f32 - fonts.line_height(weight, size)) / 2.0
}

pub struct Painter<'a> {
    pub pixmap: &'a mut Pixmap,
    pub fonts: &'a Fonts,
    pub icons: &'a mut Icons,
    pub scale: f32,
}

pub fn paint(painter: &mut Painter, layout: &Layout, content: &Content, hover: Option<Target>) {
    let Painter { pixmap, fonts, icons, scale } = painter;
    let scale = *scale;
    pixmap.fill(background());

    let text = fonts.ellipsize(Weight::Regular, TEXT_SIZE * scale, content.text, layout.text_max_width * scale);
    let text_top = centered_top(fonts, Weight::Regular, TEXT_SIZE) * scale;
    fonts.draw(pixmap, Weight::Regular, TEXT_SIZE * scale, layout.text_x * scale, text_top, foreground(), &text);

    if hover == Some(Target::Clock) {
        let hover_area = layout.clock.scaled(scale).inset(2.0 * scale);
        fill_rounded(pixmap, hover_area, CLOCK_HOVER_RADIUS * scale, button_hover());
    }
    let time_top = centered_top(fonts, Weight::Bold, CLOCK_SIZE) * scale;
    fonts.draw(pixmap, Weight::Bold, CLOCK_SIZE * scale, layout.time_x * scale, time_top, foreground(), &content.clock.time);
    let date_top = centered_top(fonts, Weight::Regular, CLOCK_SIZE) * scale;
    fonts.draw(pixmap, Weight::Regular, CLOCK_SIZE * scale, layout.date_x * scale, date_top, muted(), &content.clock.date);

    for (index, (slot, icon)) in layout.tray.iter().zip(content.tray).enumerate() {
        let slot = slot.scaled(scale);
        if hover == Some(Target::Tray(index)) {
            fill_rounded(pixmap, slot, TRAY_SLOT_RADIUS * scale, button_hover());
        }
        let Some(icon) = icon else { continue };
        let x = (slot.center_x() - icon.width() as f32 / 2.0).round() as i32;
        let y = (slot.center_y() - icon.height() as f32 / 2.0).round() as i32;
        gfx::icons::blit(pixmap, icon, x, y);
    }

    let power = layout.power.scaled(scale);
    if hover == Some(Target::Power) {
        fill_rounded(pixmap, power, POWER_BUTTON_RADIUS * scale, button_hover());
    }
    let draw_icon = |icons: &mut Icons, pixmap: &mut Pixmap, name: &str, x: f32, size: u32, tint: gfx::Color| {
        let size_px = size * scale as u32;
        let icon_y = (power.center_y() - size_px as f32 / 2.0).round() as i32;
        icons.draw_tinted(pixmap, name, (x * scale).round() as i32, icon_y, size_px, tint);
    };
    if let (Some(x), Some(name)) = (layout.bluetooth_x, status::bluetooth_icon_name(content.status.bluetooth)) {
        let tint = match content.status.bluetooth {
            Bluetooth::Connected => accent(),
            Bluetooth::On | Bluetooth::Off => bluetooth_idle(),
        };
        draw_icon(icons, pixmap, name, x, STATUS_ICON_SIZE, tint);
    }
    if let (Some(x), Some(name)) = (layout.wifi_x, status::wifi_icon_name(content.status.wifi)) {
        draw_icon(icons, pixmap, name, x, STATUS_ICON_SIZE, foreground());
    }
    if let (Some(x), Some(battery)) = (layout.battery_x, content.status.battery) {
        draw_icon(icons, pixmap, &status::battery_icon_name(battery), x, STATUS_ICON_SIZE, foreground());
        let top = centered_top(fonts, Weight::Bold, STATUS_TEXT_SIZE) * scale;
        fonts.draw(pixmap, Weight::Bold, STATUS_TEXT_SIZE * scale, layout.battery_text_x * scale, top, foreground(), &battery_label(battery));
    }
    draw_icon(icons, pixmap, POWER_ICON_NAME, layout.power_icon_x, POWER_ICON_SIZE, foreground());
}
