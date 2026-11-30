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

const ARGB_BYTES: usize = 4;

/// Builds an icon from a StatusNotifier pixmap (network-order ARGB32 bytes), fitted into a `size_px` square.
pub fn from_argb_bytes(width: u32, height: u32, argb: &[u8], size_px: u32) -> Option<Pixmap> {
    if width == 0 || height == 0 || argb.len() < width as usize * height as usize * ARGB_BYTES {
        return None;
    }
    let mut pixmap = Pixmap::new(width, height)?;
    for (dst, src) in pixmap.data_mut().chunks_exact_mut(ARGB_BYTES).zip(argb.chunks_exact(ARGB_BYTES)) {
        let alpha = src[0] as u32;
        let premultiply = |channel: u8| ((channel as u32 * alpha + 127) / 255) as u8;
        dst.copy_from_slice(&[premultiply(src[1]), premultiply(src[2]), premultiply(src[3]), src[0]]);
    }
    fit_into_square(pixmap, size_px)
}

const MAX_IMAGE_PIXELS: usize = 4096 * 4096;
const RGB_CHANNELS: usize = 3;
const RGBA_CHANNELS: usize = 4;

/// Builds an icon from 8-bit RGB(A) rows (freedesktop notification `image-data`), fitted into a `size_px` square.
pub fn from_rgba_bytes(width: u32, height: u32, rowstride: usize, channels: usize, data: &[u8], size_px: u32) -> Option<Pixmap> {
    let (w, h) = (width as usize, height as usize);
    if w == 0 || h == 0 || w * h > MAX_IMAGE_PIXELS || !(RGB_CHANNELS..=RGBA_CHANNELS).contains(&channels) {
        return None;
    }
    if rowstride < w * channels || data.len() < rowstride * (h - 1) + w * channels {
        return None;
    }
    let mut pixmap = Pixmap::new(width, height)?;
    let rows = pixmap.data_mut().chunks_exact_mut(w * 4).zip(data.chunks(rowstride));
    for (dst_row, src_row) in rows {
        for (dst, src) in dst_row.chunks_exact_mut(4).zip(src_row.chunks_exact(channels)) {
            let alpha = if channels == RGBA_CHANNELS { src[3] as u32 } else { 255 };
            let premultiply = |channel: u8| ((channel as u32 * alpha + 127) / 255) as u8;
            dst.copy_from_slice(&[premultiply(src[0]), premultiply(src[1]), premultiply(src[2]), alpha as u8]);
        }
    }
    fit_into_square(pixmap, size_px)
}

/// Recolors a monochrome (symbolic) icon: keeps the alpha channel, replaces the colour.
pub fn tint(icon: &mut Pixmap, color: Color) {
    for pixel in icon.data_mut().chunks_exact_mut(4) {
        let alpha = pixel[3] as f32 / 255.0;
        pixel[0] = (color.red() * alpha * 255.0).round() as u8;
        pixel[1] = (color.green() * alpha * 255.0).round() as u8;
        pixel[2] = (color.blue() * alpha * 255.0).round() as u8;
    }
}
