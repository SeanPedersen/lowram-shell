//! Pure layout, painting and hit-testing for one output. Layout is a list of placed [`Item`]s
//! in logical pixels, so painting and clicking can never disagree about positions.

use crate::backdrop::Backdrop;
use crate::state::{Hit, Menu, Model, PowerAction, Screen};
use crate::theme::*;
use gfx::draw::{Area, fill_rounded, stroke_rounded, with_alpha};
use gfx::{Color, Fonts, Icons, Pixmap, Weight, clock};
use std::collections::HashMap;
use std::path::PathBuf;

const ICON_THEME_DIRS: [&str; 5] = [
    "/usr/share/icons/Adwaita/symbolic/actions",
    "/usr/share/icons/Adwaita/symbolic/status",
    "/usr/share/icons/Adwaita/symbolic/categories",
    "/usr/share/icons/Adwaita/symbolic/devices",
    "/usr/share/icons/Adwaita/symbolic/ui",
];
const BAR_CLOCK_FORMAT: &str = "%a %-d %b  %H:%M";
const SHIELD_TIME_FORMAT: &str = "%H:%M";
const SHIELD_DATE_FORMAT: &str = "%A, %-d %B";
const SHIELD_TIME_POSITION: f32 = 0.22;
const COLUMN_CENTER_POSITION: f32 = 0.46;

/// Fonts, icons and decoded avatars shared by all outputs.
pub struct Assets {
    pub fonts: Fonts,
    icons: Icons,
    avatars: HashMap<(PathBuf, u32), Option<Pixmap>>,
}

impl Assets {
    pub fn load() -> Result<Self, String> {
        let fonts = Fonts::load(FONT_FAMILY).ok_or_else(|| format!("cannot load font {FONT_FAMILY}"))?;
        let icons = Icons::new(ICON_THEME_DIRS.iter().map(PathBuf::from).collect());
        Ok(Self { fonts, icons, avatars: HashMap::new() })
    }
}

#[derive(Debug, PartialEq)]
enum Element {
    /// Horizontally centered text.
    Label { text: String, size: f32, weight: Weight2, color: Tone },
    Avatar { user: Option<usize>, hit: Option<Hit> },
    UserRow(usize),
    Link(&'static str),
    IconButton { icon: &'static str, round: bool },
    Entry,
    MenuPanel,
    MenuRow { text: String, checked: bool },
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Weight2 {
    Regular,
    Bold,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Tone {
    Normal,
    Dim,
    Error,
}

struct Item {
    element: Element,
    area: Area,
    hit: Option<Hit>,
}

pub struct Layout {
    items: Vec<Item>,
}

impl Layout {
    /// Topmost clickable item under the point.
    pub fn hit_test(&self, x: f32, y: f32) -> Option<Hit> {
        for item in self.items.iter().rev() {
            if !item.area.contains(x, y) {
                continue;
            }
            // The menu panel swallows clicks so nothing beneath it reacts.
            if item.hit.is_some() || item.element == Element::MenuPanel {
                return item.hit;
            }
        }
        None
    }

    fn add(&mut self, element: Element, area: Area, hit: Option<Hit>) {
        self.items.push(Item { element, area, hit });
    }

    fn label(&mut self, text: impl Into<String>, size: f32, weight: Weight2, color: Tone, width: f32, top: f32) -> f32 {
        let height = (size * 1.5).round();
        let element = Element::Label { text: text.into(), size, weight, color };
        self.add(element, Area::new(0.0, top, width, height), None);
        top + height
    }
}

pub fn layout(model: &Model, width: f32, height: f32) -> Layout {
    let mut layout = Layout { items: Vec::new() };
    match model.screen {
        Screen::Shield => shield(&mut layout, width, height),
        Screen::UserList => user_list(&mut layout, model, width, height),
        Screen::OtherUser | Screen::Prompt => prompt(&mut layout, model, width, height),
    }
    top_bar(&mut layout, model, width);
    if model.has_session_picker() {
        let area = Area::new(width - EDGE_MARGIN - ROUND_BUTTON, height - EDGE_MARGIN - ROUND_BUTTON, ROUND_BUTTON, ROUND_BUTTON);
        layout.add(Element::IconButton { icon: "applications-system-symbolic", round: true }, area, Some(Hit::SessionButton));
    }
    menu(&mut layout, model, width, height);
    layout
}

fn top_bar(layout: &mut Layout, model: &Model, width: f32) {
    let top = (TOP_BAR_HEIGHT - BAR_BUTTON_HEIGHT) / 2.0;
    if model.screen != Screen::Shield {
        let text = clock::format_local(BAR_CLOCK_FORMAT);
        let element = Element::Label { text, size: SMALL_TEXT_SIZE, weight: Weight2::Bold, color: Tone::Normal };
        layout.add(element, Area::new(0.0, 0.0, width, TOP_BAR_HEIGHT), None);
    }
    let button = Area::new(width - GAP - BAR_BUTTON_WIDTH, top, BAR_BUTTON_WIDTH, BAR_BUTTON_HEIGHT);
    layout.add(Element::IconButton { icon: "system-shutdown-symbolic", round: false }, button, Some(Hit::PowerButton));
    let Some(percent) = model.battery_percent else { return };
    // Right-aligned against the power button: a centered label inside a box of twice the offset.
    let text = format!("{percent} %");
    let element = Element::Label { text, size: SMALL_TEXT_SIZE, weight: Weight2::Regular, color: Tone::Normal };
    let slot = Area::new(button.x - BAR_BUTTON_WIDTH - GAP, 0.0, BAR_BUTTON_WIDTH + GAP, TOP_BAR_HEIGHT);
    layout.add(element, slot, None);
}

fn shield(layout: &mut Layout, width: f32, height: f32) {
    let top = (height * SHIELD_TIME_POSITION).round();
    let below = layout.label(clock::format_local(SHIELD_TIME_FORMAT), SHIELD_TIME_SIZE, Weight2::Bold, Tone::Normal, width, top);
    layout.label(clock::format_local(SHIELD_DATE_FORMAT), SHIELD_DATE_SIZE, Weight2::Regular, Tone::Normal, width, below);
    let hint_top = height - 3.0 * BLOCK_GAP;
    layout.label("Click or press a key to unlock", SMALL_TEXT_SIZE, Weight2::Regular, Tone::Dim, width, hint_top);
}

fn user_list(layout: &mut Layout, model: &Model, width: f32, height: f32) {
    let rows = model.users.len() as f32;
    let total = rows * (USER_ROW_HEIGHT + GAP) + ENTRY_HEIGHT;
    let mut top = ((height - total) / 2.0).max(TOP_BAR_HEIGHT).round();
    let left = ((width - USER_ROW_WIDTH) / 2.0).round();
    for index in 0..model.users.len() {
        let row = Area::new(left, top, USER_ROW_WIDTH, USER_ROW_HEIGHT);
        layout.add(Element::UserRow(index), row, Some(Hit::User(index)));
        let inset = (USER_ROW_HEIGHT - AVATAR_SMALL) / 2.0;
        let avatar = Area::new(left + inset, top + inset, AVATAR_SMALL, AVATAR_SMALL);
        layout.add(Element::Avatar { user: Some(index), hit: None }, avatar, Some(Hit::User(index)));
        top += USER_ROW_HEIGHT + GAP;
    }
    let link = Area::new((width - ENTRY_WIDTH / 2.0) / 2.0, top, ENTRY_WIDTH / 2.0, ENTRY_HEIGHT);
    layout.add(Element::Link("Not listed?"), link, Some(Hit::NotListed));
}

fn prompt(layout: &mut Layout, model: &Model, width: f32, height: f32) {
    let name_height = (NAME_SIZE * 1.5).round();
    let total = AVATAR_LARGE + BLOCK_GAP + name_height + BLOCK_GAP + ENTRY_HEIGHT;
    let mut top = (height * COLUMN_CENTER_POSITION - total / 2.0).max(TOP_BAR_HEIGHT).round();
    let user = (!model.other_user).then_some(model.user).filter(|index| *index < model.users.len());
    let avatar = Area::new((width - AVATAR_LARGE) / 2.0, top, AVATAR_LARGE, AVATAR_LARGE);
    layout.add(Element::Avatar { user, hit: None }, avatar, None);
    top += AVATAR_LARGE + BLOCK_GAP;
    let name = match (model.screen, user) {
        (Screen::OtherUser, _) => "Log in as",
        (_, Some(index)) => &model.users[index].display_name,
        (_, None) => &model.typed_name,
    };
    layout.label(name, NAME_SIZE, Weight2::Bold, Tone::Normal, width, top);
    top += name_height + BLOCK_GAP;

    let entry = Area::new((width - ENTRY_WIDTH) / 2.0, top, ENTRY_WIDTH, ENTRY_HEIGHT);
    layout.add(Element::Entry, entry, None);
    if model.screen == Screen::Prompt {
        let icon = if model.reveal { "view-conceal-symbolic" } else { "view-reveal-symbolic" };
        let reveal = Area::new(entry.x + entry.w - ENTRY_HEIGHT, entry.y, ENTRY_HEIGHT, ENTRY_HEIGHT);
        layout.add(Element::IconButton { icon, round: true }, reveal, Some(Hit::Reveal));
    }
    let back = Area::new(entry.x - GAP - ROUND_BUTTON, entry.y, ROUND_BUTTON, ROUND_BUTTON);
    layout.add(Element::IconButton { icon: "go-previous-symbolic", round: true }, back, Some(Hit::Back));
    top += ENTRY_HEIGHT + GAP;

    if model.busy {
        top = layout.label("Checking…", SMALL_TEXT_SIZE, Weight2::Regular, Tone::Dim, width, top);
    }
    if let Some(message) = &model.message {
        top = layout.label(message.clone(), SMALL_TEXT_SIZE, Weight2::Regular, Tone::Error, width, top);
    }
    if model.caps_lock && model.screen == Screen::Prompt {
        layout.label("Caps Lock is on", SMALL_TEXT_SIZE, Weight2::Regular, Tone::Dim, width, top);
    }
}

fn menu(layout: &mut Layout, model: &Model, width: f32, height: f32) {
    let rows: Vec<(String, bool, Hit)> = match model.menu {
        None => return,
        Some(Menu::Power) => PowerAction::ALL
            .into_iter()
            .map(|action| {
                let confirming = model.confirming == Some(action);
                let text = if confirming { format!("Confirm {}", action.label()) } else { action.label().to_owned() };
                (text, confirming, Hit::Power(action))
            })
            .collect(),
        Some(Menu::Session) => model
            .sessions
            .iter()
            .enumerate()
            .map(|(index, name)| (name.clone(), index == model.session, Hit::Session(index)))
            .collect(),
    };
    let menu_height = rows.len() as f32 * MENU_ROW_HEIGHT + 2.0 * MENU_PADDING;
    let top = match model.menu {
        Some(Menu::Session) => height - EDGE_MARGIN - ROUND_BUTTON - GAP - menu_height,
        _ => TOP_BAR_HEIGHT + MENU_PADDING,
    };
    let panel = Area::new(width - GAP - MENU_WIDTH, top, MENU_WIDTH, menu_height);
    layout.add(Element::MenuPanel, panel, None);
    for (index, (text, checked, hit)) in rows.into_iter().enumerate() {
        let row = Area::new(panel.x + MENU_PADDING, panel.y + MENU_PADDING + index as f32 * MENU_ROW_HEIGHT, panel.w - 2.0 * MENU_PADDING, MENU_ROW_HEIGHT);
        layout.add(Element::MenuRow { text, checked }, row, Some(hit));
    }
}

struct Painter<'a> {
    pixmap: &'a mut Pixmap,
    assets: &'a mut Assets,
    scale: f32,
}

impl Painter<'_> {
    fn fill(&mut self, area: Area, radius: f32, color: Color) {
        fill_rounded(self.pixmap, area.scaled(self.scale), radius * self.scale, color);
    }

    fn outline(&mut self, area: Area, radius: f32, color: Color) {
        let inner = area.inset(FOCUS_BORDER / 2.0).scaled(self.scale);
        stroke_rounded(self.pixmap, inner, radius * self.scale, FOCUS_BORDER * self.scale, color);
    }

    fn measure(&self, weight: Weight, size: f32, text: &str) -> f32 {
        self.assets.fonts.measure(weight, size * self.scale, text) / self.scale
    }

    /// Text vertically centered in `area`, starting at `x`.
    fn text(&mut self, area: Area, x: f32, size: f32, weight: Weight, color: Color, text: &str) {
        let line = self.assets.fonts.line_height(weight, size * self.scale);
        let top = area.center_y() * self.scale - line / 2.0;
        self.assets.fonts.draw(self.pixmap, weight, size * self.scale, x * self.scale, top, color, text);
    }

    fn centered_text(&mut self, area: Area, size: f32, weight: Weight, color: Color, text: &str) {
        let x = area.center_x() - self.measure(weight, size, text) / 2.0;
        self.text(area, x, size, weight, color, text);
    }

    fn icon(&mut self, name: &str, center_x: f32, center_y: f32, size: f32, color: Color) {
        let px = (size * self.scale).round() as u32;
        let x = (center_x * self.scale - px as f32 / 2.0).round() as i32;
        let y = (center_y * self.scale - px as f32 / 2.0).round() as i32;
        self.assets.icons.draw_tinted(self.pixmap, name, x, y, px, color);
    }

    fn avatar(&mut self, area: Area, user: Option<(&PathBuf, &str)>, initial: Option<char>) {
        let px = (area.w * self.scale).round() as u32;
        if let Some((path, _)) = user {
            let image = self.assets.avatars.entry((path.clone(), px)).or_insert_with(|| load_round_image(path, px));
            if let Some(image) = image {
                let position = ((area.x * self.scale).round() as i32, (area.y * self.scale).round() as i32);
                return gfx::icons::blit(self.pixmap, image, position.0, position.1);
            }
        }
        self.fill(area, area.w / 2.0, control_idle());
        match initial {
            Some(letter) => self.centered_text(area, area.w * 0.45, Weight::Bold, text(), &letter.to_uppercase().to_string()),
            None => self.icon("avatar-default-symbolic", area.center_x(), area.center_y(), area.w * 0.5, text()),
        }
    }

    fn entry(&mut self, area: Area, model: &Model) {
        let focused = model.focus.is_none() && model.menu.is_none();
        self.fill(area, ENTRY_RADIUS, control_idle());
        if focused {
            self.outline(area, ENTRY_RADIUS, accent());
        }
        let typing_name = model.screen == Screen::OtherUser;
        let left = area.x + ENTRY_PADDING;
        let room = area.w - ENTRY_PADDING - ENTRY_HEIGHT;
        let shown = match (typing_name, model.reveal) {
            (true, _) => Some(model.typed_name.as_str()),
            (false, true) => Some(model.secret.as_str()),
            (false, false) => None,
        };
        let width = match shown {
            Some("") => 0.0,
            Some(value) => {
                // Keep the end (where the caret is) visible when the text is too long.
                let start = value.char_indices().map(|(i, _)| i).find(|i| self.measure(Weight::Regular, TEXT_SIZE, &value[*i..]) <= room);
                let tail = &value[start.unwrap_or(value.len())..];
                self.text(area, left, TEXT_SIZE, Weight::Regular, text(), tail);
                self.measure(Weight::Regular, TEXT_SIZE, tail)
            }
            None => {
                let pitch = PASSWORD_DOT + PASSWORD_DOT_GAP;
                let dots = model.secret.char_count().min((room / pitch) as usize);
                for index in 0..dots {
                    let dot = Area::new(left + index as f32 * pitch, area.center_y() - PASSWORD_DOT / 2.0, PASSWORD_DOT, PASSWORD_DOT);
                    self.fill(dot, PASSWORD_DOT / 2.0, text());
                }
                dots as f32 * pitch
            }
        };
        if width == 0.0 {
            let placeholder = if typing_name { "Username" } else { &model.prompt };
            self.text(area, left + GAP / 2.0, TEXT_SIZE, Weight::Regular, dim_text(), placeholder);
        }
        if !focused {
            return;
        }
        let caret_height = TEXT_SIZE * 1.3;
        let caret = Area::new(left + width, area.center_y() - caret_height / 2.0, CARET_WIDTH, caret_height);
        self.fill(caret, 0.0, text());
    }
}

fn load_round_image(path: &PathBuf, px: u32) -> Option<Pixmap> {
    let mut image = gfx::icons::load_image(path, px)?;
    let radius = px as f32 / 2.0;
    for (index, pixel) in image.data_mut().chunks_exact_mut(4).enumerate() {
        let (x, y) = ((index as u32 % px) as f32 + 0.5, (index as u32 / px) as f32 + 0.5);
        let coverage = (radius - (x - radius).hypot(y - radius) + 0.5).clamp(0.0, 1.0);
        for channel in pixel {
            *channel = (*channel as f32 * coverage) as u8;
        }
    }
    Some(image)
}

pub fn paint(pixmap: &mut Pixmap, assets: &mut Assets, backdrop: &Backdrop, model: &Model, layout: &Layout, scale: f32) {
    backdrop.paint(pixmap);
    let mut painter = Painter { pixmap, assets, scale };
    for item in &layout.items {
        paint_item(&mut painter, model, item);
    }
}

fn paint_item(p: &mut Painter, model: &Model, item: &Item) {
    let area = item.area;
    let hovered = item.hit.is_some() && model.hover == item.hit;
    let focused = item.hit.is_some() && model.focus == item.hit;
    let control = if hovered { control_hover() } else { control_idle() };
    match &item.element {
        Element::Label { text: value, size, weight, color } => {
            let weight = match weight {
                Weight2::Regular => Weight::Regular,
                Weight2::Bold => Weight::Bold,
            };
            let color = match color {
                Tone::Normal => text(),
                Tone::Dim => dim_text(),
                Tone::Error => error_text(),
            };
            p.centered_text(area, *size, weight, color, value);
        }
        Element::Avatar { user, .. } => {
            let account = user.and_then(|index| model.users.get(index));
            let image = account.and_then(|user| user.avatar.as_ref().map(|path| (path, user.name.as_str())));
            p.avatar(area, image, account.and_then(|user| user.display_name.chars().next()));
        }
        Element::UserRow(index) => {
            p.fill(area, USER_ROW_RADIUS, control);
            if focused {
                p.outline(area, USER_ROW_RADIUS, accent());
            }
            let name_x = area.x + USER_ROW_HEIGHT + GAP;
            p.text(area, name_x, TEXT_SIZE, Weight::Bold, text(), &model.users[*index].display_name);
        }
        Element::Link(label) => {
            if hovered || focused {
                p.fill(area, PILL_RADIUS, control);
            }
            if focused {
                p.outline(area, PILL_RADIUS, accent());
            }
            p.centered_text(area, SMALL_TEXT_SIZE, Weight::Bold, dim_text(), label);
        }
        Element::IconButton { icon, round } => {
            let flat = item.hit == Some(Hit::Reveal);
            if !flat || hovered {
                let background = if *round || hovered { control } else { with_alpha(control, 0.0) };
                p.fill(area.inset(if flat { FOCUS_BORDER * 2.0 } else { 0.0 }), PILL_RADIUS, background);
            }
            p.icon(icon, area.center_x(), area.center_y(), ICON_SIZE, text());
            if focused {
                p.outline(area, PILL_RADIUS, accent());
            }
        }
        Element::Entry => p.entry(area, model),
        Element::MenuPanel => p.fill(area, MENU_RADIUS, menu_background()),
        Element::MenuRow { text: label, checked } => {
            if hovered || focused {
                p.fill(area, MENU_ROW_RADIUS, control_hover());
            }
            if focused {
                p.outline(area, MENU_ROW_RADIUS, accent());
            }
            p.text(area, area.x + GAP, TEXT_SIZE, Weight::Regular, text(), label);
            if *checked {
                p.icon("object-select-symbolic", area.x + area.w - GAP - ICON_SIZE / 2.0, area.center_y(), ICON_SIZE, accent());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::{Kind, User};

    #[test]
    fn open_menu_covers_what_is_beneath_it() {
        let user = User { name: "ada".into(), display_name: "Ada".into(), avatar: None };
        let mut model = Model::new(Kind::Greeter, vec![user]);
        model.click(Some(Hit::PowerButton));
        let layout = layout(&model, 800.0, 600.0);
        let first_row_y = TOP_BAR_HEIGHT + 2.0 * MENU_PADDING + 1.0;
        assert_eq!(layout.hit_test(800.0 - GAP - MENU_WIDTH / 2.0, first_row_y), Some(Hit::Power(PowerAction::Suspend)));
        assert_eq!(layout.hit_test(800.0 - GAP - 1.0, TOP_BAR_HEIGHT + MENU_PADDING + 1.0), None);
    }
}
