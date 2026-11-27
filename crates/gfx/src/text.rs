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

    pub fn ellipsize(&self, weight: Weight, px: f32, text: &str, max_width: f32) -> String {
        if self.measure(weight, px, text) <= max_width {
            return text.to_owned();
        }
        let mut kept: Vec<char> = text.chars().collect();
        while !kept.is_empty() {
            kept.pop();
            let candidate: String = kept.iter().collect::<String>().trim_end().to_owned() + ELLIPSIS;
            if self.measure(weight, px, &candidate) <= max_width {
                return candidate;
            }
        }
        ELLIPSIS.to_owned()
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
