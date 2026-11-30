//! Pure layout, painting and hit-testing of the notification stack (no Wayland).
//! Cards are stacked top-down, newest first; every card has a close button in its top-right
//! corner (faint, brighter while the card is hovered). A footer offers "Clear all" for busy stacks.

use crate::model::{FOOTER_MIN_COUNT, Notification, Stack, Urgency};
use crate::theme::*;
use gfx::draw::{fill_image_rounded, fill_rounded, stroke_rounded};
use gfx::{Area, Color, Fonts, Icons, Pixmap, Weight};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    Card(u32),
    Close(u32),
    Action(u32, usize),
    ClearAll,
}

impl Hit {
    pub fn card(self) -> Option<u32> {
        match self {
            Hit::Card(id) | Hit::Close(id) | Hit::Action(id, _) => Some(id),
            Hit::ClearAll => None,
        }
    }
}

struct TextBlock {
    top: f32,
    lines: Vec<String>,
}

pub struct ActionButton {
    pub area: Area,
    /// Index into the notification's `actions`.
    pub index: usize,
    label: String,
}

pub struct CardLayout {
    pub id: u32,
    pub area: Area,
    pub close: Area,
    pub actions: Vec<ActionButton>,
    icon: Option<Area>,
    text_x: f32,
    app_name: TextBlock,
    summary: TextBlock,
    body: TextBlock,
}

pub struct Footer {
    pub area: Area,
    pub clear: Area,
    label: String,
}

pub struct Layout {
    pub size: (f32, f32),
    pub cards: Vec<CardLayout>,
    pub footer: Option<Footer>,
}

fn line_height(fonts: &Fonts, weight: Weight, size: f32) -> f32 {
    fonts.line_height(weight, size)
}

fn layout_actions(n: &Notification, fonts: &Fonts, top: f32) -> Vec<ActionButton> {
    let buttons: Vec<_> = n.button_actions().take(MAX_ACTIONS).collect();
    if buttons.is_empty() {
        return Vec::new();
    }
    let row_width = CARD_WIDTH - 2.0 * CARD_PADDING;
    let count = buttons.len() as f32;
    let width = (row_width - ACTION_SPACING * (count - 1.0)) / count;
    let label_width = width - 2.0 * CLEAR_ALL_PADDING_X;
    buttons
        .into_iter()
        .enumerate()
        .map(|(slot, (index, action))| ActionButton {
            area: Area::new(CARD_PADDING + slot as f32 * (width + ACTION_SPACING), top, width, ACTION_HEIGHT),
            index,
            label: fonts.ellipsize(Weight::Regular, ACTION_TEXT_SIZE, &action.label, label_width),
        })
        .collect()
}

fn layout_card(n: &Notification, fonts: &Fonts, y: f32) -> CardLayout {
    let icon = n.icon.as_ref().map(|_| Area::new(CARD_PADDING, CARD_PADDING, ICON_SIZE, ICON_SIZE));
    let text_x = CARD_PADDING + if icon.is_some() { ICON_SIZE + ICON_GAP } else { 0.0 };
    let text_width = CARD_WIDTH - CARD_PADDING - text_x;
    let close = Area::new(CARD_WIDTH - CLOSE_INSET - CLOSE_SIZE, CLOSE_INSET, CLOSE_SIZE, CLOSE_SIZE);

    let app_width = close.x - text_x - CLOSE_INSET;
    let app_name = TextBlock { top: CARD_PADDING, lines: vec![fonts.ellipsize(Weight::Regular, APP_NAME_SIZE, &n.app_name, app_width)] };
    let summary_top = app_name.top + line_height(fonts, Weight::Regular, APP_NAME_SIZE) + HEADER_GAP;
    let summary_lines = fonts.wrap(Weight::Bold, SUMMARY_SIZE, &n.summary, text_width, SUMMARY_MAX_LINES);
    let summary_bottom = summary_top + summary_lines.len() as f32 * line_height(fonts, Weight::Bold, SUMMARY_SIZE);
    let body_lines = fonts.wrap(Weight::Regular, BODY_SIZE, &n.body, text_width, BODY_MAX_LINES);
    let body_top = summary_bottom + if body_lines.is_empty() { 0.0 } else { BODY_GAP };
    let text_bottom = body_top + body_lines.len() as f32 * line_height(fonts, Weight::Regular, BODY_SIZE);

    let icon_bottom = icon.map_or(0.0, |area| area.y + area.h);
    let content_bottom = text_bottom.max(icon_bottom);
    let actions = layout_actions(n, fonts, content_bottom + ACTIONS_GAP);
    let bottom = actions.first().map_or(content_bottom, |button| button.area.y + button.area.h);

    // Children are laid out relative to the card, then shifted to its stack position.
    let shift = |area: Area| Area::new(area.x, area.y + y, area.w, area.h);
    CardLayout {
        id: n.id,
        area: Area::new(0.0, y, CARD_WIDTH, bottom + CARD_PADDING),
        close: shift(close),
        actions: actions.into_iter().map(|button| ActionButton { area: shift(button.area), ..button }).collect(),
        icon: icon.map(shift),
        text_x,
        app_name: TextBlock { top: app_name.top + y, lines: app_name.lines },
        summary: TextBlock { top: summary_top + y, lines: summary_lines },
        body: TextBlock { top: body_top + y, lines: body_lines },
    }
}

fn layout_footer(stack: &Stack, fonts: &Fonts, y: f32) -> Option<Footer> {
    if stack.len() < FOOTER_MIN_COUNT {
        return None;
    }
    let hidden = stack.hidden_count();
    let label = match hidden {
        0 => format!("{} notifications", stack.len()),
        _ => format!("{hidden} more"),
    };
    let area = Area::new(0.0, y, CARD_WIDTH, FOOTER_HEIGHT);
    let clear_width = fonts.measure(Weight::Regular, FOOTER_TEXT_SIZE, CLEAR_ALL_LABEL) + 2.0 * CLEAR_ALL_PADDING_X;
    let clear = Area::new(
        CARD_WIDTH - FOOTER_PADDING - clear_width,
        y + FOOTER_PADDING,
        clear_width,
        FOOTER_HEIGHT - 2.0 * FOOTER_PADDING,
    );
    Some(Footer { area, clear, label })
}

pub fn layout(stack: &Stack, fonts: &Fonts) -> Layout {
    let mut y = 0.0;
    let mut cards = Vec::new();
    for n in stack.visible() {
        let card = layout_card(n, fonts, y);
        y += card.area.h + CARD_GAP;
        cards.push(card);
    }
    let footer = layout_footer(stack, fonts, y);
    let height = footer.as_ref().map_or(y - CARD_GAP, |footer| footer.area.y + footer.area.h);
    Layout { size: (CARD_WIDTH, height.max(1.0).ceil()), cards, footer }
}

impl Layout {
    pub fn hit_test(&self, x: f32, y: f32) -> Option<Hit> {
        if self.footer.as_ref().is_some_and(|footer| footer.clear.contains(x, y)) {
            return Some(Hit::ClearAll);
        }
        let card = self.cards.iter().find(|card| card.area.contains(x, y))?;
        if card.close.contains(x, y) {
            return Some(Hit::Close(card.id));
        }
        let action = card.actions.iter().find(|button| button.area.contains(x, y));
        Some(action.map_or(Hit::Card(card.id), |button| Hit::Action(card.id, button.index)))
    }

    /// Areas that take input; the gaps between cards stay click-through.
    pub fn input_areas(&self) -> Vec<Area> {
        let cards = self.cards.iter().map(|card| card.area);
        cards.chain(self.footer.as_ref().map(|footer| footer.area)).collect()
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

    fn lines(&mut self, weight: Weight, size: f32, x: f32, block: &TextBlock, color: Color) {
        let step = self.fonts.line_height(weight, size);
        for (row, line) in block.lines.iter().enumerate() {
            self.label(weight, size, x, block.top + row as f32 * step, color, line);
        }
    }

    fn symbol(&mut self, name: &str, area: Area, size: f32, color: Color) {
        let px = (size * self.scale).round() as u32;
        let x = (area.center_x() * self.scale).round() as i32 - px as i32 / 2;
        let y = (area.center_y() * self.scale).round() as i32 - px as i32 / 2;
        self.icons.draw_tinted(self.pixmap, name, x, y, px, color);
    }

    fn image(&mut self, image: &Pixmap, area: Area, radius: f32) {
        fill_image_rounded(self.pixmap, image, area.scaled(self.scale), radius * self.scale);
    }
}

fn shade(hover: Option<Hit>, hit: Hit, idle: Color, hovered: Color) -> Color {
    if hover == Some(hit) { hovered } else { idle }
}

fn paint_card(p: &mut Painter, n: &Notification, card: &CardLayout, hover: Option<Hit>) {
    let card_hovered = hover.and_then(Hit::card) == Some(n.id);
    let clickable_hover = card_hovered && hover == Some(Hit::Card(n.id));
    p.shape(card.area, CARD_RADIUS, if clickable_hover { card_hover() } else { card_background() });
    match n.urgency {
        Urgency::Critical => p.border(card.area, CARD_RADIUS, CRITICAL_BORDER, critical_border()),
        _ => p.border(card.area, CARD_RADIUS, CARD_BORDER, card_border()),
    }

    if let (Some(icon), Some(area)) = (n.icon.as_ref(), card.icon) {
        p.image(&icon.pixmap, area, if icon.is_image { IMAGE_RADIUS } else { 0.0 });
    }
    p.lines(Weight::Regular, APP_NAME_SIZE, card.text_x, &card.app_name, muted());
    p.lines(Weight::Bold, SUMMARY_SIZE, card.text_x, &card.summary, text());
    p.lines(Weight::Regular, BODY_SIZE, card.text_x, &card.body, text_secondary());

    let close_hit = Hit::Close(n.id);
    if card_hovered {
        p.shape(card.close, PILL_RADIUS, shade(hover, close_hit, control_idle(), control_hover()));
    }
    let close_color = if card_hovered { text() } else { close_idle() };
    p.symbol(CLOSE_ICON, card.close, CLOSE_ICON_SIZE, close_color);

    for button in &card.actions {
        let hit = Hit::Action(n.id, button.index);
        p.shape(button.area, PILL_RADIUS, shade(hover, hit, control_idle(), control_hover()));
        p.centered_label(Weight::Regular, ACTION_TEXT_SIZE, button.area, text(), &button.label);
    }
}

fn paint_footer(p: &mut Painter, footer: &Footer, hover: Option<Hit>) {
    p.shape(footer.area, PILL_RADIUS, card_background());
    p.border(footer.area, PILL_RADIUS, CARD_BORDER, card_border());
    let top = footer.area.center_y() - p.fonts.line_height(Weight::Regular, FOOTER_TEXT_SIZE) / 2.0;
    p.label(Weight::Regular, FOOTER_TEXT_SIZE, footer.area.x + CARD_PADDING, top, muted(), &footer.label);
    p.shape(footer.clear, PILL_RADIUS, shade(hover, Hit::ClearAll, control_idle(), control_hover()));
    p.centered_label(Weight::Regular, FOOTER_TEXT_SIZE, footer.clear, text(), CLEAR_ALL_LABEL);
}

pub fn paint(p: &mut Painter, stack: &Stack, layout: &Layout, hover: Option<Hit>) {
    p.pixmap.fill(Color::TRANSPARENT);
    for (n, card) in stack.visible().iter().zip(&layout.cards) {
        paint_card(p, n, card, hover);
    }
    if let Some(footer) = &layout.footer {
        paint_footer(p, footer, hover);
    }
}
