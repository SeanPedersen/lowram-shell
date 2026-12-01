//! Text rendering with a variable font (regular and bold instances of one file).

use crate::draw::blend_pixel;
use ab_glyph::{Font, FontRef, PxScale, ScaleFont, VariableFont, point};
use std::process::Command;
use tiny_skia::{Color, Pixmap};

const REGULAR_WEIGHT: f32 = 400.0;
const BOLD_WEIGHT: f32 = 700.0;
const ELLIPSIS: &str = "…";
const FALLBACK_FONT_PATH: &str = "/usr/share/fonts/Adwaita/AdwaitaSans-Regular.ttf";

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Weight {
    Regular,
    Bold,
}

pub struct Fonts {
    regular: FontRef<'static>,
    bold: FontRef<'static>,
}

fn font_path(family: &str) -> String {
    let matched = Command::new("fc-match").args(["-f", "%{file}", family]).output().ok();
    matched
        .and_then(|out| String::from_utf8(out.stdout).ok())
        .filter(|path| !path.is_empty())
        .unwrap_or_else(|| FALLBACK_FONT_PATH.to_owned())
}

impl Fonts {
    pub fn load(family: &str) -> Option<Self> {
        let bytes: &'static [u8] = Box::leak(std::fs::read(font_path(family)).ok()?.into_boxed_slice());
        let mut regular = FontRef::try_from_slice(bytes).ok()?;
        let mut bold = FontRef::try_from_slice(bytes).ok()?;
        regular.set_variation(b"wght", REGULAR_WEIGHT);
        bold.set_variation(b"wght", BOLD_WEIGHT);
        Some(Self { regular, bold })
    }

    fn font(&self, weight: Weight) -> &FontRef<'static> {
        match weight {
            Weight::Regular => &self.regular,
            Weight::Bold => &self.bold,
        }
    }

    fn scale(&self, weight: Weight, px: f32) -> PxScale {
        self.font(weight).pt_to_px_scale(px).unwrap_or(PxScale::from(px))
    }

    pub fn line_height(&self, weight: Weight, px: f32) -> f32 {
        let scaled = self.font(weight).as_scaled(self.scale(weight, px));
        scaled.ascent() - scaled.descent()
    }

    pub fn measure(&self, weight: Weight, px: f32, text: &str) -> f32 {
        let scaled = self.font(weight).as_scaled(self.scale(weight, px));
        let mut width = 0.0;
        let mut previous = None;
        for ch in text.chars() {
            let id = scaled.glyph_id(ch);
            if let Some(prev) = previous {
                width += scaled.kern(prev, id);
            }
            width += scaled.h_advance(id);
            previous = Some(id);
        }
        width
    }

    /// Shortens `text` with a trailing ellipsis to fit `max_width`. One pass over cumulative
    /// advances (O(n)) instead of re-measuring every shorter candidate.
    pub fn ellipsize(&self, weight: Weight, px: f32, text: &str, max_width: f32) -> String {
        if self.measure(weight, px, text) <= max_width {
            return text.to_owned();
        }
        let budget = max_width - self.measure(weight, px, ELLIPSIS);
        let scaled = self.font(weight).as_scaled(self.scale(weight, px));
        let mut width = 0.0;
        let mut previous = None;
        let mut fitting_end = 0;
        for (offset, ch) in text.char_indices() {
            let id = scaled.glyph_id(ch);
            if let Some(prev) = previous {
                width += scaled.kern(prev, id);
            }
            width += scaled.h_advance(id);
            if width > budget {
                break;
            }
            previous = Some(id);
            fitting_end = offset + ch.len_utf8();
        }
        text[..fitting_end].trim_end().to_owned() + ELLIPSIS
    }

    /// Greedy word wrap honouring `\n`; words wider than a line are broken by characters.
    /// When the text needs more than `max_lines`, the last kept line ends in an ellipsis.
    pub fn wrap(&self, weight: Weight, px: f32, text: &str, max_width: f32, max_lines: usize) -> Vec<String> {
        let mut lines = Vec::new();
        for paragraph in text.split('\n') {
            let mut current = String::new();
            for word in paragraph.split_whitespace() {
                let candidate = if current.is_empty() { word.to_owned() } else { format!("{current} {word}") };
                if self.measure(weight, px, &candidate) <= max_width {
                    current = candidate;
                    continue;
                }
                if !current.is_empty() {
                    lines.push(std::mem::take(&mut current));
                }
                current = self.break_word(weight, px, word, max_width, &mut lines);
            }
            lines.push(current);
            if lines.len() > max_lines {
                break;
            }
        }
        while lines.last().is_some_and(String::is_empty) {
            lines.pop();
        }
        if lines.len() <= max_lines {
            return lines;
        }
        lines.truncate(max_lines);
        if let Some(last) = lines.last_mut() {
            *last = self.ellipsize(weight, px, &format!("{last}{ELLIPSIS}"), max_width);
        }
        lines
    }

    /// Pushes full-width chunks of an overlong word and returns the remaining tail.
    fn break_word(&self, weight: Weight, px: f32, word: &str, max_width: f32, lines: &mut Vec<String>) -> String {
        let mut chunk = String::new();
        for ch in word.chars() {
            chunk.push(ch);
            if chunk.chars().count() > 1 && self.measure(weight, px, &chunk) > max_width {
                chunk.pop();
                lines.push(std::mem::replace(&mut chunk, ch.to_string()));
            }
        }
        chunk
    }

    /// Draws `text` with its line box starting at `top`.
    pub fn draw(&self, pm: &mut Pixmap, weight: Weight, px: f32, x: f32, top: f32, color: Color, text: &str) {
        let scaled = self.font(weight).as_scaled(self.scale(weight, px));
        let baseline = top + scaled.ascent();
        let mut cursor = x;
        let mut previous = None;
        let width = pm.width() as i32;
        let height = pm.height() as i32;
        for ch in text.chars() {
            let id = scaled.glyph_id(ch);
            if let Some(prev) = previous {
                cursor += scaled.kern(prev, id);
            }
            let glyph = id.with_scale_and_position(scaled.scale(), point(cursor, baseline));
            cursor += scaled.h_advance(id);
            previous = Some(id);
            let Some(outlined) = scaled.outline_glyph(glyph) else { continue };
            let bounds = outlined.px_bounds();
            let data = pm.data_mut();
            outlined.draw(|gx, gy, coverage| {
                let px_x = bounds.min.x as i32 + gx as i32;
                let px_y = bounds.min.y as i32 + gy as i32;
                if px_x < 0 || px_y < 0 || px_x >= width || px_y >= height {
                    return;
                }
                let index = ((px_y * width + px_x) * 4) as usize;
                blend_pixel(&mut data[index..index + 4], color, coverage);
            });
        }
    }
}
