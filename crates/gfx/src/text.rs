//! Text rendering with a variable font (regular and bold instances of one file).

use crate::draw::blend_pixel;
use ab_glyph::{Font, FontRef, PxScale, ScaleFont, VariableFont, point};
use std::cell::RefCell;
use std::collections::HashMap;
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

/// Horizontal sub-pixel positions a glyph bitmap is cached at (quarter pixels).
const SUBPIXEL_STEPS: f32 = 4.0;
/// Bound on cached glyph bitmaps (a few KB each at most); the cache restarts when exceeded.
const MAX_CACHED_GLYPHS: usize = 4096;

/// Rasterised glyph coverage relative to its integer origin on the baseline.
struct GlyphBitmap {
    left: i32,
    top: i32,
    width: usize,
    coverage: Vec<u8>,
}

type GlyphKey = (bool, u32, u16, u8);

pub struct Fonts {
    regular: FontRef<'static>,
    bold: FontRef<'static>,
    glyphs: RefCell<HashMap<GlyphKey, Option<GlyphBitmap>>>,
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
        Some(Self { regular, bold, glyphs: RefCell::new(HashMap::new()) })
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

    fn rasterise(font: &FontRef<'static>, scale: PxScale, id: ab_glyph::GlyphId, subpixel: u8) -> Option<GlyphBitmap> {
        let origin = point(subpixel as f32 / SUBPIXEL_STEPS, 0.0);
        let outlined = font.outline_glyph(id.with_scale_and_position(scale, origin))?;
        let bounds = outlined.px_bounds();
        let (width, height) = (bounds.width().ceil() as usize, bounds.height().ceil() as usize);
        let mut coverage = vec![0u8; width * height];
        outlined.draw(|gx, gy, value| {
            if let Some(cell) = coverage.get_mut(gy as usize * width + gx as usize) {
                *cell = (value * 255.0).round() as u8;
            }
        });
        Some(GlyphBitmap { left: bounds.min.x as i32, top: bounds.min.y as i32, width, coverage })
    }

    /// Draws `text` with its line box starting at `top`. Glyph bitmaps are cached per
    /// (weight, size, glyph, quarter-pixel offset), so scrolling only blits.
    pub fn draw(&self, pm: &mut Pixmap, weight: Weight, px: f32, x: f32, top: f32, color: Color, text: &str) {
        let font = self.font(weight);
        let scaled = font.as_scaled(self.scale(weight, px));
        let baseline = (top + scaled.ascent()).round() as i32;
        let mut cursor = x;
        let mut previous = None;
        let width = pm.width() as i32;
        let height = pm.height() as i32;
        let mut cache = self.glyphs.borrow_mut();
        if cache.len() > MAX_CACHED_GLYPHS {
            cache.clear();
        }
        for ch in text.chars() {
            let id = scaled.glyph_id(ch);
            if let Some(prev) = previous {
                cursor += scaled.kern(prev, id);
            }
            let origin_x = cursor.floor();
            let subpixel = ((cursor - origin_x) * SUBPIXEL_STEPS) as u8;
            cursor += scaled.h_advance(id);
            previous = Some(id);
            let key = (weight == Weight::Bold, px.to_bits(), id.0, subpixel);
            let bitmap = cache.entry(key).or_insert_with(|| Self::rasterise(font, scaled.scale(), id, subpixel));
            let Some(bitmap) = bitmap else { continue };
            let data = pm.data_mut();
            let (left, glyph_top) = (origin_x as i32 + bitmap.left, baseline + bitmap.top);
            for (row, line) in bitmap.coverage.chunks_exact(bitmap.width.max(1)).enumerate() {
                let py = glyph_top + row as i32;
                if py < 0 || py >= height {
                    continue;
                }
                for (col, &value) in line.iter().enumerate() {
                    let px_x = left + col as i32;
                    if value == 0 || px_x < 0 || px_x >= width {
                        continue;
                    }
                    let index = ((py * width + px_x) * 4) as usize;
                    blend_pixel(&mut data[index..index + 4], color, value as f32 / 255.0);
                }
            }
        }
    }
}
