//! Icon loading: SVGs from icon-theme directories rendered once per size and cached.
//! Symbolic icons are used as alpha masks and tinted with the requested colour.

use crate::draw::blend_pixel;
use resvg::{tiny_skia::Transform, usvg};
use std::collections::HashMap;
use std::path::PathBuf;
use tiny_skia::{Color, Pixmap};

pub struct Icons {
    search_dirs: Vec<PathBuf>,
    cache: HashMap<(String, u32), Option<Pixmap>>,
}

impl Icons {
    pub fn new(search_dirs: Vec<PathBuf>) -> Self {
        Self { search_dirs, cache: HashMap::new() }
    }

    fn locate(&self, name: &str) -> Option<PathBuf> {
        self.search_dirs
            .iter()
            .map(|dir| dir.join(format!("{name}.svg")))
            .find(|path| path.is_file())
    }

    fn render(&self, name: &str, size_px: u32) -> Option<Pixmap> {
        let data = std::fs::read(self.locate(name)?).ok()?;
        let tree = usvg::Tree::from_data(&data, &usvg::Options::default()).ok()?;
        let mut pixmap = Pixmap::new(size_px, size_px)?;
        let factor = size_px as f32 / tree.size().width().max(1.0);
        resvg::render(&tree, Transform::from_scale(factor, factor), &mut pixmap.as_mut());
        Some(pixmap)
    }

    /// Draws the icon's alpha channel tinted with `color`, top-left at (`x`, `y`).
    pub fn draw_tinted(&mut self, target: &mut Pixmap, name: &str, x: i32, y: i32, size_px: u32, color: Color) {
        let key = (name.to_owned(), size_px);
        if !self.cache.contains_key(&key) {
            let rendered = self.render(name, size_px);
            self.cache.insert(key.clone(), rendered);
        }
        let Some(Some(mask)) = self.cache.get(&key) else { return };
        let (tw, th) = (target.width() as i32, target.height() as i32);
        let data = target.data_mut();
        for (row, mask_row) in mask.data().chunks_exact(size_px as usize * 4).enumerate() {
            let ty = y + row as i32;
            if ty < 0 || ty >= th {
                continue;
            }
            for (col, mask_px) in mask_row.chunks_exact(4).enumerate() {
                let tx = x + col as i32;
                if tx < 0 || tx >= tw {
                    continue;
                }
                let index = ((ty * tw + tx) * 4) as usize;
                blend_pixel(&mut data[index..index + 4], color, mask_px[3] as f32 / 255.0);
            }
        }
    }

    pub fn clear(&mut self) {
        self.cache.clear();
    }
}

/// Loads an SVG or PNG file as a colour image fitted into a `size_px` square.
pub fn load_image(path: &std::path::Path, size_px: u32) -> Option<Pixmap> {
    let data = std::fs::read(path).ok()?;
    let is_svg = path.extension().is_some_and(|ext| ext.eq_ignore_ascii_case("svg"));
    let source = if is_svg { render_svg_fitted(&data, size_px)? } else { Pixmap::decode_png(&data).ok()? };
    fit_into_square(source, size_px)
}

fn render_svg_fitted(data: &[u8], size_px: u32) -> Option<Pixmap> {
    let tree = usvg::Tree::from_data(data, &usvg::Options::default()).ok()?;
    let extent = tree.size().width().max(tree.size().height()).max(1.0);
    let factor = size_px as f32 / extent;
    let mut pixmap = Pixmap::new(size_px, size_px)?;
    let offset_x = (size_px as f32 - tree.size().width() * factor) / 2.0;
    let offset_y = (size_px as f32 - tree.size().height() * factor) / 2.0;
    let transform = Transform::from_scale(factor, factor).post_translate(offset_x, offset_y);
    resvg::render(&tree, transform, &mut pixmap.as_mut());
    Some(pixmap)
}

/// Box-filter halving keeps large raster icons sharp when shrunk to dock size.
fn halve(source: &Pixmap) -> Option<Pixmap> {
    let (width, height) = (source.width() / 2, source.height() / 2);
    let mut halved = Pixmap::new(width.max(1), height.max(1))?;
    let stride = source.width() as usize * 4;
    let data = source.data();
    let halved_width = halved.width() as usize;
    for y in 0..halved.height() as usize {
        for x in 0..halved_width {
            for channel in 0..4 {
                let at = |dy: usize, dx: usize| data[(y * 2 + dy) * stride + (x * 2 + dx) * 4 + channel] as u32;
                let sum = at(0, 0) + at(0, 1) + at(1, 0) + at(1, 1);
                halved.data_mut()[(y * halved_width + x) * 4 + channel] = (sum / 4) as u8;
            }
        }
    }
    Some(halved)
}

fn fit_into_square(mut source: Pixmap, size_px: u32) -> Option<Pixmap> {
    while source.width() >= size_px * 2 && source.height() >= size_px * 2 {
        source = halve(&source)?;
    }
    if source.width() == size_px && source.height() == size_px {
        return Some(source);
    }
    let extent = source.width().max(source.height()) as f32;
    let factor = size_px as f32 / extent;
    let mut target = Pixmap::new(size_px, size_px)?;
    let offset_x = (size_px as f32 - source.width() as f32 * factor) / 2.0;
    let offset_y = (size_px as f32 - source.height() as f32 * factor) / 2.0;
    let paint = tiny_skia::PixmapPaint { quality: tiny_skia::FilterQuality::Bicubic, ..Default::default() };
    let transform = Transform::from_scale(factor, factor).post_translate(offset_x, offset_y);
    target.draw_pixmap(0, 0, source.as_ref(), &paint, transform, None);
    Some(target)
}

/// Source-over composite of `source` onto `target` at integer position.
pub fn blit(target: &mut Pixmap, source: &Pixmap, x: i32, y: i32) {
    target.draw_pixmap(x, y, source.as_ref(), &tiny_skia::PixmapPaint::default(), Transform::identity(), None);
}
