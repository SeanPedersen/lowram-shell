//! Pure layout, painting and hit-testing of the dialog card (no Wayland).

use crate::model::{Control, Model, Tone};
use crate::theme::*;
use gfx::draw::{fill_rounded, stroke_rounded, with_alpha};
use gfx::{Area, Color, Fonts, Icons, Pixmap, Weight};

const TITLE: &str = "Authentication Required";

struct TextBlock {
    area: Area,
    lines: Vec<String>,
}

pub struct Layout {
    pub size: (f32, f32),
    badge: Area,
    title: Area,
    message: TextBlock,
    field: Area,
    reveal: Area,
    notice: TextBlock,
    cancel: Area,
    authenticate: Area,
}

fn text_block(fonts: &Fonts, size: f32, content: &str, max_lines: usize, x: f32, top: f32, width: f32) -> TextBlock {
    let lines = fonts.wrap(Weight::Regular, size, content, width, max_lines);
    let height = lines.len() as f32 * fonts.line_height(Weight::Regular, size);
    TextBlock { area: Area::new(x, top, width, height), lines }
}

pub fn layout(model: &Model, fonts: &Fonts) -> Layout {
    let width = CARD_WIDTH - 2.0 * CARD_PADDING;
    let left = CARD_PADDING;
    let badge = Area::new((CARD_WIDTH - BADGE_SIZE) / 2.0, CARD_PADDING, BADGE_SIZE, BADGE_SIZE);
    let title = Area::new(left, badge.y + badge.h + GAP, width, fonts.line_height(Weight::Bold, TITLE_SIZE));
    let message = text_block(fonts, TEXT_SIZE, &model.request.message, MESSAGE_MAX_LINES, left, title.y + title.h + GAP, width);

    let field = Area::new(left, (message.area.y + message.area.h + BLOCK_GAP).round(), width, FIELD_HEIGHT);
    let reveal_side = FIELD_HEIGHT - 2.0 * REVEAL_INSET;
    let reveal = Area::new(field.x + field.w - REVEAL_INSET - reveal_side, field.y + REVEAL_INSET, reveal_side, reveal_side);

    let notice_text = model.notice().map_or("", |(content, _)| content);
    let mut notice = text_block(fonts, SMALL_TEXT_SIZE, notice_text, NOTICE_MAX_LINES, left, field.y + field.h + GAP, width);
    // One line is always reserved so the buttons stay put when a short notice appears.
    notice.area.h = notice.area.h.max(fonts.line_height(Weight::Regular, SMALL_TEXT_SIZE));

    let buttons_top = (notice.area.y + notice.area.h + NOTICE_GAP).round();
    let button_width = (width - GAP) / 2.0;
    let cancel = Area::new(left, buttons_top, button_width, BUTTON_HEIGHT);
    let authenticate = Area::new(left + button_width + GAP, buttons_top, button_width, BUTTON_HEIGHT);
    let size = (CARD_WIDTH, buttons_top + BUTTON_HEIGHT + CARD_PADDING);
    Layout { size, badge, title, message, field, reveal, notice, cancel, authenticate }
}

impl Layout {
    pub fn hit_test(&self, x: f32, y: f32) -> Option<Control> {
        let controls = [
            (self.reveal, Control::Reveal),
            (self.field, Control::Field),
            (self.cancel, Control::Cancel),
            (self.authenticate, Control::Authenticate),
        ];
        controls.into_iter().find(|(area, _)| area.contains(x, y)).map(|(_, control)| control)
    }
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

    fn border(&mut self, area: Area, radius: f32, width: f32, color: Color) {
        let inner = area.inset(width / 2.0).scaled(self.scale);
        stroke_rounded(self.pixmap, inner, radius * self.scale, width * self.scale, color);
    }

    fn label(&mut self, weight: Weight, size: f32, x: f32, top: f32, color: Color, content: &str) {
        self.fonts.draw(self.pixmap, weight, size * self.scale, x * self.scale, top * self.scale, color, content);
    }

    fn centered_label(&mut self, weight: Weight, size: f32, area: Area, color: Color, content: &str) {
        let x = area.center_x() - self.fonts.measure(weight, size, content) / 2.0;
        let top = area.center_y() - self.fonts.line_height(weight, size) / 2.0;
        self.label(weight, size, x, top, color, content);
    }

    fn centered_lines(&mut self, size: f32, block: &TextBlock, color: Color) {
        let height = self.fonts.line_height(Weight::Regular, size);
        for (row, line) in block.lines.iter().enumerate() {
            let area = Area::new(block.area.x, block.area.y + row as f32 * height, block.area.w, height);
            self.centered_label(Weight::Regular, size, area, color, line);
        }
    }

    fn symbol(&mut self, name: &str, area: Area, size: f32, color: Color) {
        let px = (size * self.scale).round() as u32;
        let x = (area.center_x() * self.scale).round() as i32 - px as i32 / 2;
        let y = (area.center_y() * self.scale).round() as i32 - px as i32 / 2;
        self.icons.draw_tinted(self.pixmap, name, x, y, px, color);
    }

    fn focus_ring(&mut self, model: &Model, control: Control, area: Area, radius: f32, color: Color) {
        if model.focus == control {
            self.border(area, radius, FOCUS_BORDER, color);
        }
    }

    /// Paints the typed text or its dots and returns the width taken.
    fn field_content(&mut self, model: &Model, left: f32, room: f32, area: Area) -> f32 {
        if !model.reveal {
            let pitch = PASSWORD_DOT + PASSWORD_DOT_GAP;
            let dots = model.secret.char_count().min((room / pitch) as usize);
            for index in 0..dots {
                let dot = Area::new(left + index as f32 * pitch, area.center_y() - PASSWORD_DOT / 2.0, PASSWORD_DOT, PASSWORD_DOT);
                self.shape(dot, PASSWORD_DOT / 2.0, text());
            }
            return dots as f32 * pitch;
        }
        let value = model.secret.as_str();
        let measure = |content: &str| self.fonts.measure(Weight::Regular, TEXT_SIZE, content);
        // Keep the end (where the caret is) visible when the text is too long.
        let start = value.char_indices().map(|(index, _)| index).find(|index| measure(&value[*index..]) <= room);
        let tail = &value[start.unwrap_or(value.len())..];
        let width = measure(tail);
        let top = area.center_y() - self.fonts.line_height(Weight::Regular, TEXT_SIZE) / 2.0;
        self.label(Weight::Regular, TEXT_SIZE, left, top, text(), tail);
        width
    }

    fn field(&mut self, model: &Model, layout: &Layout) {
        let area = layout.field;
        self.shape(area, FIELD_RADIUS, control_idle());
        self.focus_ring(model, Control::Field, area, FIELD_RADIUS, accent());
        let left = area.x + FIELD_PADDING;
        let room = layout.reveal.x - GAP - left;
        let width = self.field_content(model, left, room, area);
        if model.secret.is_empty() {
            let prompt = self.fonts.ellipsize(Weight::Regular, TEXT_SIZE, &model.prompt, room);
            let top = area.center_y() - self.fonts.line_height(Weight::Regular, TEXT_SIZE) / 2.0;
            self.label(Weight::Regular, TEXT_SIZE, left + CARET_WIDTH * 2.0, top, muted(), &prompt);
        }
        if model.focus == Control::Field && !model.checking {
            let caret = Area::new(left + width, area.center_y() - CARET_HEIGHT / 2.0, CARET_WIDTH, CARET_HEIGHT);
            self.shape(caret, 0.0, text());
        }

        if model.hover == Some(Control::Reveal) {
            self.shape(layout.reveal, PILL_RADIUS, control_hover());
        }
        self.focus_ring(model, Control::Reveal, layout.reveal, PILL_RADIUS, accent());
        self.symbol(if model.reveal { CONCEAL_ICON } else { REVEAL_ICON }, layout.reveal, SMALL_ICON_SIZE, text_secondary());
    }

    fn buttons(&mut self, model: &Model, layout: &Layout) {
        let hovered = |control| model.hover == Some(control);
        let background = if hovered(Control::Cancel) { control_hover() } else { control_idle() };
        self.shape(layout.cancel, PILL_RADIUS, background);
        self.focus_ring(model, Control::Cancel, layout.cancel, PILL_RADIUS, accent());
        self.centered_label(Weight::Bold, TEXT_SIZE, layout.cancel, text(), "Cancel");

        let opacity = if model.can_submit() { 1.0 } else { DISABLED_OPACITY };
        let background = if model.can_submit() && hovered(Control::Authenticate) { accent_hover() } else { accent() };
        self.shape(layout.authenticate, PILL_RADIUS, with_alpha(background, opacity));
        self.focus_ring(model, Control::Authenticate, layout.authenticate, PILL_RADIUS, text());
        self.centered_label(Weight::Bold, TEXT_SIZE, layout.authenticate, with_alpha(text(), opacity), "Authenticate");
    }
}

pub fn paint(p: &mut Painter, model: &Model, layout: &Layout) {
    p.pixmap.fill(Color::TRANSPARENT);
    let card = Area::new(0.0, 0.0, layout.size.0, layout.size.1);
    p.shape(card, CARD_RADIUS, card_background());
    p.border(card, CARD_RADIUS, CARD_BORDER, card_border());

    p.shape(layout.badge, PILL_RADIUS, control_idle());
    p.symbol(LOCK_ICON, layout.badge, BADGE_ICON_SIZE, text());
    p.centered_label(Weight::Bold, TITLE_SIZE, layout.title, text(), TITLE);
    p.centered_lines(TEXT_SIZE, &layout.message, text_secondary());
    p.field(model, layout);
    if let Some((_, tone)) = model.notice() {
        let color = match tone {
            Tone::Dim => muted(),
            Tone::Warning => warning_text(),
            Tone::Error => error_text(),
        };
        p.centered_lines(SMALL_TEXT_SIZE, &layout.notice, color);
    }
    p.buttons(model, layout);
}
