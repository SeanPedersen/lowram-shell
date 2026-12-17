//! Window layout, hit-testing and painting. Pure of Wayland: renders to a `Pixmap`.
//!
//! Painting order matters: list rows are drawn first, then the opaque header and footer
//! bands cover whatever scrolled underneath them, so no clip mask or extra buffer is needed.

use crate::model::{Hit, Model, Page, Row, RowKind, PAGES};
use crate::theme::*;
use gfx::draw::{fill_rounded, flatten_over, with_alpha};
use gfx::{Area, Fonts, Icons, Pixmap, Weight};
use tiny_skia::Color;

pub const LOG_LINE_HEIGHT: f32 = 20.0;
const LOG_PADDING_Y: f32 = 8.0;
const LOG_FONT_SIZE: f32 = FONT_SIZE * DETAIL_FONT_SCALE;

pub struct PromptLayout {
    pub field: Area,
    /// Eye toggle at the right end of the field.
    pub reveal: Area,
    pub connect: Area,
    pub cancel: Area,
}

pub struct RowLayout {
    pub index: usize,
    pub area: Area,
    pub buttons: Vec<(usize, Area)>,
    pub info: Option<Area>,
    pub switch: Option<Area>,
    pub reveal: Option<Area>,
    pub copy: Option<Area>,
    pub prompt: Option<PromptLayout>,
}

pub struct Layout {
    pub size: (f32, f32),
    pub sidebar_items: Vec<(Page, Area)>,
    pub header: Area,
    pub toggle: Area,
    /// False on pages without a radio switch (the toggle area is then unused).
    pub has_toggle: bool,
    pub scan: Area,
    pub viewport: Area,
    pub footer: Area,
    pub log_toggle: Option<Area>,
    pub log_copy: Option<Area>,
    pub log_lines: Vec<String>,
    pub rows: Vec<RowLayout>,
    pub max_scroll: f32,
}

impl Layout {
    pub fn hit_test(&self, x: f32, y: f32) -> Option<Hit> {
        if let Some((page, _)) = self.sidebar_items.iter().find(|(_, area)| area.contains(x, y)) {
            return Some(Hit::Page(*page));
        }
        if self.log_toggle.is_some_and(|toggle| toggle.contains(x, y)) {
            return Some(Hit::ToggleLogs);
        }
        if self.log_copy.is_some_and(|copy| copy.contains(x, y)) {
            return Some(Hit::CopyLogs);
        }
        if self.log_copy.is_some() {
            return None;
        }
        if self.has_toggle && self.toggle.contains(x, y) {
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

    fn visible_log_lines(&self) -> usize {
        ((self.viewport.h - 2.0 * LOG_PADDING_Y) / LOG_LINE_HEIGHT) as usize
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
            if prompt.reveal.contains(x, y) {
                return Some(Hit::PromptReveal);
            }
            if prompt.field.contains(x, y) {
                return Some(Hit::PromptField);
            }
        }
        if let Some((button, _)) = self.buttons.iter().find(|(_, area)| area.contains(x, y)) {
            return Some(Hit::Button(self.index, *button));
        }
        if self.copy.is_some_and(|copy| copy.contains(x, y)) {
            return Some(Hit::Copy(self.index));
        }
        if self.reveal.is_some_and(|reveal| reveal.contains(x, y)) {
            return Some(Hit::Reveal(self.index));
        }
        if self.switch.is_some_and(|switch| switch.contains(x, y)) {
            return Some(Hit::RowSwitch(self.index));
        }
        if self.info.is_some_and(|info| info.contains(x, y)) {
            return Some(Hit::Info(self.index));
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

fn detail_lines(row: &Row) -> usize {
    row.details.len() + usize::from(row.reveals_password)
}

fn details_height(row: &Row) -> f32 {
    2.0 * DETAILS_PADDING_Y + detail_lines(row) as f32 * DETAIL_LINE_HEIGHT
}

fn row_height(row: &Row, expanded: bool, prompt_open: bool) -> f32 {
    if row.kind == RowKind::Section {
        return SECTION_HEIGHT;
    }
    let details = if expanded { details_height(row) } else { 0.0 };
    let prompt = if prompt_open { PROMPT_HEIGHT } else { 0.0 };
    ROW_HEIGHT + details + prompt
}

fn layout_prompt(area: Area, fonts: &Fonts) -> PromptLayout {
    let top = area.y + area.h - PROMPT_HEIGHT;
    let button_y = top + (PROMPT_HEIGHT - BUTTON_HEIGHT) / 2.0 - ROW_GAP / 2.0;
    let connect_w = button_width(fonts, "Connect");
    let cancel_w = button_width(fonts, "Cancel");
    let right = area.x + area.w - ROW_PADDING_X;
    let connect = Area::new(right - connect_w, button_y, connect_w, BUTTON_HEIGHT);
    let cancel = Area::new(connect.x - BUTTON_GAP - cancel_w, button_y, cancel_w, BUTTON_HEIGHT);
    let field_x = area.x + ROW_PADDING_X;
    let field = Area::new(field_x, button_y, cancel.x - BUTTON_GAP - field_x, BUTTON_HEIGHT);
    let reveal_side = BUTTON_HEIGHT - 2.0 * PROMPT_REVEAL_INSET;
    let reveal = Area::new(field.x + field.w - PROMPT_REVEAL_INSET - reveal_side, field.y + PROMPT_REVEAL_INSET, reveal_side, reveal_side);
    PromptLayout { field, reveal, connect, cancel }
}

/// Clickable value part of the trailing "Password" line.
fn reveal_area(row: &Row, area: Area, fonts: &Fonts) -> Option<Area> {
    if !row.reveals_password {
        return None;
    }
    let label_x = area.x + ROW_PADDING_X + ICON_SIZE + ICON_TEXT_GAP;
    let label_width = detail_label_width(row, fonts);
    let x = label_x + label_width + DETAILS_LABEL_GAP;
    let y = area.y + ROW_HEIGHT + DETAILS_PADDING_Y + row.details.len() as f32 * DETAIL_LINE_HEIGHT;
    Some(Area::new(x, y, area.x + area.w - ROW_PADDING_X - x, DETAIL_LINE_HEIGHT))
}

/// Once the password is shown, the line's right end becomes a "Copy" link.
fn split_reveal(reveal: Option<Area>, revealed: bool, fonts: &Fonts) -> (Option<Area>, Option<Area>) {
    let Some(reveal) = reveal.filter(|_| revealed) else { return (reveal, None) };
    let copy_w = fonts.measure(Weight::Regular, FONT_SIZE * DETAIL_FONT_SCALE, COPY_LABEL) + 2.0 * COPY_PADDING_X;
    let copy = Area::new(reveal.x + reveal.w - copy_w, reveal.y, copy_w, reveal.h);
    (Some(Area::new(reveal.x, reveal.y, reveal.w - copy_w, reveal.h)), Some(copy))
}

fn detail_label_width(row: &Row, fonts: &Fonts) -> f32 {
    let size = FONT_SIZE * DETAIL_FONT_SCALE;
    let labels = row.details.iter().map(|(label, _)| label.as_str()).chain(row.reveals_password.then_some(PASSWORD_LABEL));
    labels.map(|label| fonts.measure(Weight::Regular, size, label)).fold(0.0, f32::max)
}

fn layout_info(row: &Row, area: Area) -> Option<Area> {
    if row.details.is_empty() {
        return None;
    }
    let x = area.x + area.w - ROW_PADDING_X - INFO_BUTTON;
    Some(Area::new(x, area.y + (ROW_HEIGHT - INFO_BUTTON) / 2.0, INFO_BUTTON, INFO_BUTTON))
}

/// Row switch, left of the info chevron.
fn layout_switch(row: &Row, area: Area, info: Option<Area>) -> Option<Area> {
    row.switch.as_ref()?;
    let right = info.map_or(area.x + area.w - ROW_PADDING_X, |info| info.x - BUTTON_GAP);
    Some(Area::new(right - SWITCH_WIDTH, area.y + (ROW_HEIGHT - SWITCH_HEIGHT) / 2.0, SWITCH_WIDTH, SWITCH_HEIGHT))
}

/// Buttons right-aligned before the switch / info chevron (whichever is leftmost).
fn layout_buttons(row: &Row, area: Area, trailing: Option<Area>, fonts: &Fonts) -> Vec<(usize, Area)> {
    let y = area.y + (ROW_HEIGHT - BUTTON_HEIGHT) / 2.0;
    let mut right = trailing.map_or(area.x + area.w - ROW_PADDING_X, |control| control.x - BUTTON_GAP);
    let mut placed: Vec<(usize, Area)> = row
        .buttons
        .iter()
        .enumerate()
        .rev()
        .map(|(index, button)| {
            let width = button.icon().map_or_else(|| button_width(fonts, button.label), |_| BUTTON_HEIGHT);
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
    let has_toggle = model.page.has_radio();
    let toggle = Area::new(content_x + content_w - SWITCH_WIDTH, toggle_y, SWITCH_WIDTH, SWITCH_HEIGHT);
    let scan_right = if has_toggle { toggle.x - BUTTON_GAP } else { content_x + content_w };
    let scan = Area::new(scan_right - ICON_BUTTON, (HEADER_HEIGHT - ICON_BUTTON) / 2.0, ICON_BUTTON, ICON_BUTTON);
    let footer = Area::new(SIDEBAR_WIDTH, height - FOOTER_HEIGHT, width - SIDEBAR_WIDTH, FOOTER_HEIGHT);
    let viewport = Area::new(SIDEBAR_WIDTH, HEADER_HEIGHT, width - SIDEBAR_WIDTH, footer.y - HEADER_HEIGHT);
    let log_toggle = (!model.logs.is_empty()).then(|| {
        Area::new(content_x + content_w - INFO_BUTTON, footer.center_y() - INFO_BUTTON / 2.0, INFO_BUTTON, INFO_BUTTON)
    });
    let log_copy = model.logs_open.then(|| {
        let w = button_width(fonts, "Copy logs");
        Area::new(content_x + content_w - w, header.center_y() - BUTTON_HEIGHT / 2.0, w, BUTTON_HEIGHT)
    });
    let mut layout = Layout {
        size, sidebar_items, header, toggle, has_toggle, scan, viewport, footer, log_toggle, log_copy,
        log_lines: Vec::new(), rows: Vec::new(), max_scroll: 0.0,
    };
    if model.logs_open {
        for entry in &model.logs {
            if !layout.log_lines.is_empty() {
                layout.log_lines.push(String::new());
            }
            layout.log_lines.extend(fonts.wrap(Weight::Regular, LOG_FONT_SIZE, entry, content_w, usize::MAX));
        }
        layout.max_scroll = layout.log_lines.len().saturating_sub(layout.visible_log_lines()) as f32 * LOG_LINE_HEIGHT;
        return layout;
    }

    let scroll = model.scroll[model.page.index()];
    let mut y = HEADER_HEIGHT - scroll;
    let mut placed = Vec::with_capacity(rows.len());
    for (index, row) in rows.iter().enumerate() {
        let prompt_open = row.kind == RowKind::Item && model.prompt.as_ref().is_some_and(|prompt| prompt.ssid == row.key);
        let expanded = row.kind == RowKind::Item && model.expanded.as_deref() == Some(row.key.as_str());
        let row_h = row_height(row, expanded, prompt_open);
        let area = Area::new(content_x, y, content_w, row_h);
        y += row_h + ROW_GAP;
        let info = layout_info(row, area).filter(|_| row.kind == RowKind::Item);
        let switch = layout_switch(row, area, info);
        let (reveal, copy) = split_reveal(expanded.then(|| reveal_area(row, area, fonts)).flatten(), model.revealed_for(&row.key).is_some(), fonts);
        placed.push(RowLayout {
            index,
            area,
            buttons: layout_buttons(row, area, switch.or(info), fonts),
            info,
            switch,
            reveal,
            copy,
            prompt: prompt_open.then(|| layout_prompt(area, fonts)),
        });
    }
    let content_height = y + scroll - HEADER_HEIGHT;
    let max_scroll = (content_height - viewport.h).max(0.0);
    layout.rows = placed;
    layout.max_scroll = max_scroll;
    layout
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
        self.sized_icon(name, center_x, center_y, ICON_SIZE, color);
    }

    fn sized_icon(&mut self, name: &str, center_x: f32, center_y: f32, side: f32, color: Color) {
        let size = (side * self.scale).round() as u32;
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

fn paint_switch(p: &mut Painter, area: Area, on: bool, hovered: bool) {
    let track = match (on, hovered) {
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
    if layout.has_toggle {
        paint_switch(p, layout.toggle, model.radio_enabled(), model.hover == Some(Hit::Toggle));
    }
}

fn paint_footer(p: &mut Painter, model: &Model, layout: &Layout) {
    p.shape(layout.footer, 0.0, window_background());
    let Some(status) = &model.status else { return };
    let color = if status.is_error { destructive_text() } else { with_alpha(text(), DETAIL_OPACITY) };
    let size = FONT_SIZE * DETAIL_FONT_SCALE;
    let x = SIDEBAR_WIDTH + CONTENT_PADDING;
    let right = layout.log_toggle.map_or(layout.footer.x + layout.footer.w - CONTENT_PADDING, |toggle| toggle.x - BUTTON_GAP);
    let shown = p.fonts.ellipsize(Weight::Regular, size, &status.text, right - x);
    p.centered_label(Weight::Regular, size, x, layout.footer.center_y(), color, &shown);
}

fn paint_logs(p: &mut Painter, model: &Model, layout: &Layout, copy: Area) {
    let x = layout.viewport.x + CONTENT_PADDING;
    p.centered_label(Weight::Bold, FONT_SIZE * TITLE_FONT_SCALE, x, layout.header.center_y(), text(), "Status logs");
    let copy_label = if model.logs_copied { "Copied" } else { "Copy logs" };
    paint_button(p, model, Hit::CopyLogs, copy, copy_label, false);
    let first = (model.log_scroll / LOG_LINE_HEIGHT) as usize;
    for (index, line) in layout.log_lines.iter().skip(first).take(layout.visible_log_lines()).enumerate() {
        let y = layout.viewport.y + LOG_PADDING_Y + index as f32 * LOG_LINE_HEIGHT;
        p.label(Weight::Regular, LOG_FONT_SIZE, x, y, text(), line);
    }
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

/// The end of `text` that fits `max_width`: while typing, the caret end stays visible.
fn fit_tail<'a>(fonts: &Fonts, size: f32, text: &'a str, max_width: f32) -> &'a str {
    let mut starts = text.char_indices().map(|(at, _)| at);
    starts.find(|&at| fonts.measure(Weight::Regular, size, &text[at..]) <= max_width).map_or("", |at| &text[at..])
}

fn paint_prompt(p: &mut Painter, model: &Model, layout: &PromptLayout) {
    let Some(prompt) = &model.prompt else { return };
    let waiting = model.prompt_waiting();
    p.shape(layout.field, PILL_RADIUS, field_background());
    let size = FONT_SIZE;
    let x = layout.field.x + PROMPT_FIELD_PADDING_X;
    let center_y = layout.field.center_y();
    let max_width = layout.reveal.x - PROMPT_REVEAL_GAP - x;
    let hint = with_alpha(text(), PROMPT_HINT_OPACITY);
    if waiting {
        p.centered_label(Weight::Regular, size, x, center_y, hint, "Connecting…");
    } else {
        let masked: String;
        let content = if prompt.show_password {
            prompt.password.as_str()
        } else {
            masked = prompt.password.chars().map(|_| PASSWORD_DOT).collect();
            masked.as_str()
        };
        if content.is_empty() {
            p.centered_label(Weight::Regular, size, x, center_y, hint, "Password");
        }
        let shown = fit_tail(p.fonts, size, content, max_width);
        p.centered_label(Weight::Regular, size, x, center_y, text(), shown);
        let caret_x = x + p.fonts.measure(Weight::Regular, size, shown);
        let caret_h = p.fonts.line_height(Weight::Regular, size);
        p.shape(Area::new(caret_x, center_y - caret_h / 2.0, CARET_WIDTH, caret_h), 0.0, text());
    }
    let eye = if prompt.show_password { "view-conceal-symbolic" } else { "view-reveal-symbolic" };
    p.shape(layout.reveal, PILL_RADIUS, shade(model, Hit::PromptReveal, Color::TRANSPARENT, control_hover()));
    p.icon(eye, layout.reveal.center_x(), layout.reveal.center_y(), with_alpha(text(), DETAIL_OPACITY));
    paint_button(p, model, Hit::PromptCancel, layout.cancel, "Cancel", false);
    paint_button(p, model, Hit::PromptConnect, layout.connect, "Connect", !waiting);
}

fn paint_item(p: &mut Painter, model: &Model, row: &Row, placed: &RowLayout) {
    let area = placed.area;
    let card = Area::new(area.x, area.y, area.w, area.h);
    let clickable = row.primary.is_some();
    let expanded = model.expanded.as_deref() == Some(row.key.as_str());
    let idle = if row.highlighted { control_hover() } else { control_idle() };
    let background = if clickable { shade(model, Hit::Row(placed.index), idle, control_hover()) } else { idle };
    p.shape(card, ROW_RADIUS, flatten_over(window_background(), background));

    let center_y = area.y + ROW_HEIGHT / 2.0;
    p.icon(row.icon, area.x + ROW_PADDING_X + ICON_SIZE / 2.0, center_y, text());
    let text_x = area.x + ROW_PADDING_X + ICON_SIZE + ICON_TEXT_GAP;
    let right_edge = area.x + area.w - ROW_PADDING_X;
    let controls_left = placed.buttons.first().map(|(_, button)| button.x).or(placed.switch.map(|switch| switch.x)).or(placed.info.map(|info| info.x)).unwrap_or(right_edge);
    let max_width = controls_left - BUTTON_GAP - text_x;
    let detail_size = FONT_SIZE * DETAIL_FONT_SCALE;
    let stack = p.fonts.line_height(Weight::Bold, FONT_SIZE) + p.fonts.line_height(Weight::Regular, detail_size);
    let top = center_y - stack / 2.0;
    let title = p.fonts.ellipsize(Weight::Bold, FONT_SIZE, &row.title, max_width);
    p.label(Weight::Bold, FONT_SIZE, text_x, top, text(), &title);
    let detail_top = top + p.fonts.line_height(Weight::Bold, FONT_SIZE);
    let detail_color = with_alpha(text(), DETAIL_OPACITY);
    let detail_inset = row.detail_icon.map_or(0.0, |_| DETAIL_ICON_SIZE + DETAIL_ICON_GAP);
    if let Some(icon) = row.detail_icon {
        let icon_y = detail_top + p.fonts.line_height(Weight::Regular, detail_size) / 2.0;
        p.sized_icon(icon, text_x + DETAIL_ICON_SIZE / 2.0, icon_y, DETAIL_ICON_SIZE, detail_color);
    }
    let detail = p.fonts.ellipsize(Weight::Regular, detail_size, &row.detail, max_width - detail_inset);
    p.label(Weight::Regular, detail_size, text_x + detail_inset, detail_top, detail_color, &detail);

    for (index, button_area) in &placed.buttons {
        let hit = Hit::Button(placed.index, *index);
        let button = &row.buttons[*index];
        if let Some(icon) = button.icon() {
            p.shape(*button_area, PILL_RADIUS, shade(model, hit, control_idle(), control_hover()));
            p.icon(icon, button_area.center_x(), button_area.center_y(), text());
        } else {
            paint_button(p, model, hit, *button_area, button.label, false);
        }
    }
    if let (Some(area), Some(switch)) = (placed.switch, &row.switch) {
        paint_switch(p, area, switch.on, model.hover == Some(Hit::RowSwitch(placed.index)));
    }
    if let Some(info) = placed.info {
        paint_info_button(p, model, Hit::Info(placed.index), info, expanded);
    }
    if expanded {
        paint_details(p, model, row, placed, text_x);
    }
    if let Some(prompt) = &placed.prompt {
        paint_prompt(p, model, prompt);
    }
}

fn paint_info_button(p: &mut Painter, model: &Model, hit: Hit, area: Area, expanded: bool) {
    let background = if expanded { control_hover() } else { shade(model, hit, Color::TRANSPARENT, control_hover()) };
    p.shape(area, PILL_RADIUS, background);
    let tint = if expanded { text() } else { with_alpha(text(), DETAIL_OPACITY) };
    let chevron = if expanded { "pan-up-symbolic" } else { "pan-down-symbolic" };
    p.icon(chevron, area.center_x(), area.center_y(), tint);
}

/// Hairline, then dim label left and value right-aligned, one line per property.
fn paint_details(p: &mut Painter, model: &Model, row: &Row, placed: &RowLayout, label_x: f32) {
    let area = placed.area;
    let separator = Area::new(area.x + ROW_PADDING_X, area.y + ROW_HEIGHT - SEPARATOR_THICKNESS, area.w - 2.0 * ROW_PADDING_X, SEPARATOR_THICKNESS);
    p.shape(separator, 0.0, with_alpha(text(), SEPARATOR_OPACITY));
    let size = FONT_SIZE * DETAIL_FONT_SCALE;
    let right_edge = area.x + area.w - ROW_PADDING_X;
    let label_width = detail_label_width(row, p.fonts);
    let value_max = right_edge - label_x - label_width - DETAILS_LABEL_GAP;
    let first_line_center = area.y + ROW_HEIGHT + DETAILS_PADDING_Y + DETAIL_LINE_HEIGHT / 2.0;
    for (line, (label, value)) in row.details.iter().enumerate() {
        let center_y = first_line_center + line as f32 * DETAIL_LINE_HEIGHT;
        p.centered_label(Weight::Regular, size, label_x, center_y, with_alpha(text(), DETAIL_OPACITY), label);
        let shown = p.fonts.ellipsize(Weight::Regular, size, value, value_max);
        let value_x = right_edge - p.fonts.measure(Weight::Regular, size, &shown);
        p.centered_label(Weight::Regular, size, value_x, center_y, text(), &shown);
    }
    paint_password_line(p, model, row, placed, label_x, size);
}

/// "Show" link while hidden; the key in clear text plus a "Copy" link once revealed
/// (clicking the key hides it again).
fn paint_password_line(p: &mut Painter, model: &Model, row: &Row, placed: &RowLayout, label_x: f32, size: f32) {
    let Some(reveal) = placed.reveal else { return };
    let center_y = reveal.center_y();
    p.centered_label(Weight::Regular, size, label_x, center_y, with_alpha(text(), DETAIL_OPACITY), PASSWORD_LABEL);
    let link_color = |hit: Hit| if model.hover == Some(hit) { accent_hover() } else { accent() };
    let (value, color) = match model.revealed_for(&row.key) {
        Some(password) => (password, text()),
        None => ("Show", link_color(Hit::Reveal(placed.index))),
    };
    let shown = p.fonts.ellipsize(Weight::Regular, size, value, reveal.w);
    let value_x = reveal.x + reveal.w - p.fonts.measure(Weight::Regular, size, &shown);
    p.centered_label(Weight::Regular, size, value_x, center_y, color, &shown);
    let Some(copy) = placed.copy else { return };
    let label_x = copy.x + COPY_PADDING_X;
    p.centered_label(Weight::Regular, size, label_x, center_y, link_color(Hit::Copy(placed.index)), COPY_LABEL);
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
    if let Some(copy) = layout.log_copy {
        paint_logs(p, model, layout, copy);
    } else {
        paint_page(p, model, rows, layout);
    }
    paint_footer(p, model, layout);
    if let Some(toggle) = layout.log_toggle {
        paint_info_button(p, model, Hit::ToggleLogs, toggle, model.logs_open);
    }
    paint_sidebar(p, model, layout);
}

fn paint_page(p: &mut Painter, model: &Model, rows: &[Row], layout: &Layout) {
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
}
