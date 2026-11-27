//! Window layout, hit-testing and painting. Pure of Wayland: renders to a `Pixmap`.
//!
//! Painting order matters: list rows are drawn first, then the opaque header and footer
//! bands cover whatever scrolled underneath them, so no clip mask or extra buffer is needed.

use crate::model::{Hit, Model, Page, Row, RowKind, PAGES};
use crate::theme::*;
use gfx::draw::{fill_rounded, with_alpha};
use gfx::{Area, Fonts, Icons, Pixmap, Weight};
use tiny_skia::Color;

pub struct PromptLayout {
    pub field: Area,
    pub connect: Area,
    pub cancel: Area,
}

pub struct RowLayout {
    pub index: usize,
    pub area: Area,
    pub buttons: Vec<(usize, Area)>,
    pub prompt: Option<PromptLayout>,
}

pub struct Layout {
    pub size: (f32, f32),
    pub sidebar_items: Vec<(Page, Area)>,
    pub header: Area,
    pub toggle: Area,
    pub scan: Area,
    pub viewport: Area,
    pub footer: Area,
    pub rows: Vec<RowLayout>,
    pub max_scroll: f32,
}

impl Layout {
    pub fn hit_test(&self, x: f32, y: f32) -> Option<Hit> {
        if let Some((page, _)) = self.sidebar_items.iter().find(|(_, area)| area.contains(x, y)) {
            return Some(Hit::Page(*page));
        }
        if self.toggle.contains(x, y) {
            return Some(Hit::Toggle);
        }
        if self.scan.contains(x, y) {
            return Some(Hit::Scan);
        }
        if !self.viewport.contains(x, y) {
            return None;
        }
        self.rows.iter().find(|row| row.area.contains(x, y)).and_then(|row| row.hit_test(x, y))
    }
}

impl RowLayout {
    fn hit_test(&self, x: f32, y: f32) -> Option<Hit> {
        if let Some(prompt) = &self.prompt {
            if prompt.connect.contains(x, y) {
                return Some(Hit::PromptConnect);
            }
            if prompt.cancel.contains(x, y) {
                return Some(Hit::PromptCancel);
            }
            if prompt.field.contains(x, y) {
                return Some(Hit::PromptField);
            }
        }
        if let Some((button, _)) = self.buttons.iter().find(|(_, area)| area.contains(x, y)) {
            return Some(Hit::Button(self.index, *button));
        }
        Some(Hit::Row(self.index))
    }
}

fn button_width(fonts: &Fonts, label: &str) -> f32 {
    fonts.measure(Weight::Bold, button_text_size(), label) + 2.0 * BUTTON_PADDING_X
}

fn button_text_size() -> f32 {
    FONT_SIZE * BUTTON_FONT_SCALE
}

fn row_height(row: &Row, prompt_open: bool) -> f32 {
    match (&row.kind, prompt_open) {
        (RowKind::Section, _) => SECTION_HEIGHT,
        (RowKind::Item, false) => ROW_HEIGHT,
        (RowKind::Item, true) => ROW_HEIGHT + PROMPT_HEIGHT,
    }
}

fn layout_prompt(area: Area, fonts: &Fonts) -> PromptLayout {
    let top = area.y + ROW_HEIGHT;
    let button_y = top + (PROMPT_HEIGHT - BUTTON_HEIGHT) / 2.0 - ROW_GAP / 2.0;
    let connect_w = button_width(fonts, "Connect");
    let cancel_w = button_width(fonts, "Cancel");
    let right = area.x + area.w - ROW_PADDING_X;
    let connect = Area::new(right - connect_w, button_y, connect_w, BUTTON_HEIGHT);
    let cancel = Area::new(connect.x - BUTTON_GAP - cancel_w, button_y, cancel_w, BUTTON_HEIGHT);
    let field_x = area.x + ROW_PADDING_X;
    let field = Area::new(field_x, button_y, cancel.x - BUTTON_GAP - field_x, BUTTON_HEIGHT);
    PromptLayout { field, connect, cancel }
}

fn layout_buttons(row: &Row, area: Area, fonts: &Fonts) -> Vec<(usize, Area)> {
    let y = area.y + (ROW_HEIGHT - BUTTON_HEIGHT) / 2.0;
    let mut right = area.x + area.w - ROW_PADDING_X;
    let mut placed: Vec<(usize, Area)> = row
        .buttons
        .iter()
        .enumerate()
        .rev()
        .map(|(index, button)| {
            let width = button_width(fonts, button.label);
            right -= width;
            let button_area = Area::new(right, y, width, BUTTON_HEIGHT);
            right -= BUTTON_GAP;
            (index, button_area)
        })
        .collect();
    placed.reverse();
    placed
}

pub fn layout(model: &Model, rows: &[Row], size: (f32, f32), fonts: &Fonts) -> Layout {
    let (width, height) = size;
    let sidebar_items = PAGES
        .iter()
        .enumerate()
        .map(|(index, page)| {
            let y = SIDEBAR_PADDING + index as f32 * (SIDEBAR_ITEM_HEIGHT + SIDEBAR_ITEM_GAP);
            (*page, Area::new(SIDEBAR_PADDING, y, SIDEBAR_WIDTH - 2.0 * SIDEBAR_PADDING, SIDEBAR_ITEM_HEIGHT))
        })
        .collect();

    let content_x = SIDEBAR_WIDTH + CONTENT_PADDING;
    let content_w = (width - content_x - CONTENT_PADDING).max(0.0);
    let header = Area::new(SIDEBAR_WIDTH, 0.0, width - SIDEBAR_WIDTH, HEADER_HEIGHT);
    let toggle_y = (HEADER_HEIGHT - SWITCH_HEIGHT) / 2.0;
    let toggle = Area::new(content_x + content_w - SWITCH_WIDTH, toggle_y, SWITCH_WIDTH, SWITCH_HEIGHT);
    let scan = Area::new(toggle.x - BUTTON_GAP - ICON_BUTTON, (HEADER_HEIGHT - ICON_BUTTON) / 2.0, ICON_BUTTON, ICON_BUTTON);
    let footer = Area::new(SIDEBAR_WIDTH, height - FOOTER_HEIGHT, width - SIDEBAR_WIDTH, FOOTER_HEIGHT);
    let viewport = Area::new(SIDEBAR_WIDTH, HEADER_HEIGHT, width - SIDEBAR_WIDTH, footer.y - HEADER_HEIGHT);

    let scroll = model.scroll[model.page.index()];
    let mut y = HEADER_HEIGHT - scroll;
    let mut placed = Vec::with_capacity(rows.len());
    for (index, row) in rows.iter().enumerate() {
        let prompt_open = row.kind == RowKind::Item && model.prompt.as_ref().is_some_and(|prompt| prompt.ssid == row.key);
        let row_h = row_height(row, prompt_open);
        let area = Area::new(content_x, y, content_w, row_h);
        y += row_h + ROW_GAP;
        placed.push(RowLayout {
            index,
            area,
            buttons: layout_buttons(row, area, fonts),
            prompt: prompt_open.then(|| layout_prompt(area, fonts)),
        });
    }
    let content_height = y + scroll - HEADER_HEIGHT;
    let max_scroll = (content_height - viewport.h).max(0.0);
    Layout { size, sidebar_items, header, toggle, scan, viewport, footer, rows: placed, max_scroll }
}

pub struct Painter<'a> {
    pub pixmap: &'a mut Pixmap,
    pub fonts: &'a Fonts,
    pub icons: &'a mut Icons,
    pub scale: f32,
}

impl Painter<'_> {
    fn shape(&mut self, area: Area, radius: f32, color: Color) {
        fill_rounded(self.pixmap, area.scaled(self.scale), radius * self.scale, color);
    }

    fn icon(&mut self, name: &str, center_x: f32, center_y: f32, color: Color) {
        let size = (ICON_SIZE * self.scale).round() as u32;
        let x = (center_x * self.scale).round() as i32 - size as i32 / 2;
        let y = (center_y * self.scale).round() as i32 - size as i32 / 2;
        self.icons.draw_tinted(self.pixmap, name, x, y, size, color);
    }

    fn label(&mut self, weight: Weight, size: f32, x: f32, top: f32, color: Color, content: &str) {
        self.fonts.draw(self.pixmap, weight, size * self.scale, x * self.scale, top * self.scale, color, content);
    }

    fn centered_label(&mut self, weight: Weight, size: f32, x: f32, center_y: f32, color: Color, content: &str) {
        let top = center_y - self.fonts.line_height(weight, size) / 2.0;
        self.label(weight, size, x, top, color, content);
    }
}

fn shade(model: &Model, hit: Hit, idle: Color, hover: Color) -> Color {
    match (model.pressed == Some(hit), model.hover == Some(hit)) {
        (true, _) => control_pressed(),
        (_, true) => hover,
        _ => idle,
    }
}

fn paint_sidebar(p: &mut Painter, model: &Model, layout: &Layout) {
    let sidebar = Area::new(0.0, 0.0, SIDEBAR_WIDTH, layout.size.1);
    p.shape(sidebar, 0.0, sidebar_background());
    for (page, area) in &layout.sidebar_items {
        let selected = *page == model.page;
        let background = match (selected, model.hover == Some(Hit::Page(*page))) {
            (true, _) => accent(),
            (_, true) => control_hover(),
            _ => Color::TRANSPARENT,
        };
        p.shape(*area, ROW_RADIUS, background);
        p.icon(page.icon(), area.x + ROW_PADDING_X + ICON_SIZE / 2.0, area.center_y(), text());
        let label_x = area.x + ROW_PADDING_X + ICON_SIZE + ICON_TEXT_GAP;
        p.centered_label(Weight::Bold, FONT_SIZE, label_x, area.center_y(), text(), page.title());
    }
}

fn paint_switch(p: &mut Painter, model: &Model, area: Area) {
    let on = model.radio_enabled();
    let track = match (on, model.hover == Some(Hit::Toggle)) {
        (true, true) => accent_hover(),
        (true, false) => accent(),
        (false, true) => control_hover(),
        (false, false) => switch_off(),
    };
    p.shape(area, PILL_RADIUS, track);
    let knob = area.h - 2.0 * SWITCH_KNOB_INSET;
    let knob_x = if on { area.x + area.w - SWITCH_KNOB_INSET - knob } else { area.x + SWITCH_KNOB_INSET };
    p.shape(Area::new(knob_x, area.y + SWITCH_KNOB_INSET, knob, knob), PILL_RADIUS, text());
}

fn paint_header(p: &mut Painter, model: &Model, layout: &Layout) {
    p.shape(layout.header, 0.0, window_background());
    let title_size = FONT_SIZE * TITLE_FONT_SCALE;
    p.centered_label(Weight::Bold, title_size, SIDEBAR_WIDTH + CONTENT_PADDING, layout.header.center_y(), text(), model.page.title());
    if model.radio_enabled() {
        let busy = model.scanning[model.page.index()];
        let background = if busy { accent() } else { shade(model, Hit::Scan, control_idle(), control_hover()) };
        p.shape(layout.scan, PILL_RADIUS, background);
        p.icon("view-refresh-symbolic", layout.scan.center_x(), layout.scan.center_y(), text());
    }
    paint_switch(p, model, layout.toggle);
}

fn paint_footer(p: &mut Painter, model: &Model, layout: &Layout) {
    p.shape(layout.footer, 0.0, window_background());
    let Some(status) = &model.status else { return };
    let color = if status.is_error { destructive_text() } else { with_alpha(text(), DETAIL_OPACITY) };
    let size = FONT_SIZE * DETAIL_FONT_SCALE;
    let x = SIDEBAR_WIDTH + CONTENT_PADDING;
    let shown = p.fonts.ellipsize(Weight::Regular, size, &status.text, layout.footer.w - 2.0 * CONTENT_PADDING);
    p.centered_label(Weight::Regular, size, x, layout.footer.center_y(), color, &shown);
}

fn paint_button(p: &mut Painter, model: &Model, hit: Hit, area: Area, label: &str, primary: bool) {
    let background = match (primary, model.hover == Some(hit)) {
        (true, true) => accent_hover(),
        (true, false) => accent(),
        _ => shade(model, hit, control_idle(), control_hover()),
    };
    p.shape(area, PILL_RADIUS, background);
    let size = button_text_size();
    let label_x = area.x + (area.w - p.fonts.measure(Weight::Bold, size, label)) / 2.0;
    p.centered_label(Weight::Bold, size, label_x, area.center_y(), text(), label);
}

fn paint_prompt(p: &mut Painter, model: &Model, prompt: &PromptLayout) {
    p.shape(prompt.field, PILL_RADIUS, field_background());
    let size = FONT_SIZE;
    let x = prompt.field.x + PROMPT_FIELD_PADDING_X;
    let password = model.prompt.as_ref().map(|prompt| prompt.password.as_str()).unwrap_or_default();
    let dots: String = password.chars().map(|_| PASSWORD_DOT).collect();
    let max_width = prompt.field.w - 2.0 * PROMPT_FIELD_PADDING_X;
    if dots.is_empty() {
        let hint = with_alpha(text(), 0.4);
        p.centered_label(Weight::Regular, size, x, prompt.field.center_y(), hint, "Password");
    }
    let shown = p.fonts.ellipsize(Weight::Regular, size, &dots, max_width);
    p.centered_label(Weight::Regular, size, x, prompt.field.center_y(), text(), &shown);
    let caret_x = x + p.fonts.measure(Weight::Regular, size, &shown);
    let caret_h = p.fonts.line_height(Weight::Regular, size);
    p.shape(Area::new(caret_x, prompt.field.center_y() - caret_h / 2.0, CARET_WIDTH, caret_h), 0.0, text());
    paint_button(p, model, Hit::PromptCancel, prompt.cancel, "Cancel", false);
    paint_button(p, model, Hit::PromptConnect, prompt.connect, "Connect", true);
}

fn paint_item(p: &mut Painter, model: &Model, row: &Row, placed: &RowLayout) {
    let area = placed.area;
    let card = Area::new(area.x, area.y, area.w, area.h);
    let clickable = row.primary.is_some();
    let idle = if row.highlighted { control_hover() } else { control_idle() };
    let background = if clickable { shade(model, Hit::Row(placed.index), idle, control_hover()) } else { idle };
    p.shape(card, ROW_RADIUS, background);

    let center_y = area.y + ROW_HEIGHT / 2.0;
    p.icon(row.icon, area.x + ROW_PADDING_X + ICON_SIZE / 2.0, center_y, text());
    let text_x = area.x + ROW_PADDING_X + ICON_SIZE + ICON_TEXT_GAP;
    let buttons_left = placed.buttons.first().map(|(_, button)| button.x).unwrap_or(area.x + area.w - ROW_PADDING_X);
    let max_width = buttons_left - BUTTON_GAP - text_x;
    let detail_size = FONT_SIZE * DETAIL_FONT_SCALE;
    let stack = p.fonts.line_height(Weight::Bold, FONT_SIZE) + p.fonts.line_height(Weight::Regular, detail_size);
    let top = center_y - stack / 2.0;
    let title = p.fonts.ellipsize(Weight::Bold, FONT_SIZE, &row.title, max_width);
    p.label(Weight::Bold, FONT_SIZE, text_x, top, text(), &title);
    let detail_top = top + p.fonts.line_height(Weight::Bold, FONT_SIZE);
    p.label(Weight::Regular, detail_size, text_x, detail_top, with_alpha(text(), DETAIL_OPACITY), &row.detail);

    for (index, button_area) in &placed.buttons {
        let hit = Hit::Button(placed.index, *index);
        paint_button(p, model, hit, *button_area, row.buttons[*index].label, false);
    }
    if let Some(prompt) = &placed.prompt {
        paint_prompt(p, model, prompt);
    }
}

fn paint_section(p: &mut Painter, row: &Row, placed: &RowLayout) {
    let size = FONT_SIZE * DETAIL_FONT_SCALE;
    let x = placed.area.x + ROW_PADDING_X / 2.0;
    p.centered_label(Weight::Bold, size, x, placed.area.center_y() + ROW_GAP, with_alpha(text(), DETAIL_OPACITY), &row.title);
}

fn paint_empty_message(p: &mut Painter, message: &str, viewport: Area) {
    let width = p.fonts.measure(Weight::Regular, FONT_SIZE, message);
    let x = viewport.center_x() - width / 2.0;
    p.centered_label(Weight::Regular, FONT_SIZE, x, viewport.center_y(), with_alpha(text(), DETAIL_OPACITY), message);
}

pub fn paint(p: &mut Painter, model: &Model, rows: &[Row], layout: &Layout) {
    p.pixmap.fill(window_background());
    for placed in &layout.rows {
        let visible = placed.area.y + placed.area.h > layout.viewport.y && placed.area.y < layout.viewport.y + layout.viewport.h;
        if !visible {
            continue;
        }
        let row = &rows[placed.index];
        match row.kind {
            RowKind::Section => paint_section(p, row, placed),
            RowKind::Item => paint_item(p, model, row, placed),
        }
    }
    if let Some(message) = model.empty_message() {
        paint_empty_message(p, message, layout.viewport);
    }
    paint_header(p, model, layout);
    paint_footer(p, model, layout);
    paint_sidebar(p, model, layout);
}
