//! Screen background: a solid colour, or a wallpaper kept only as a tiny blurred and dimmed
//! thumbnail that is stretched back over the output on each repaint (a few hundred KB of RAM
//! instead of a full-resolution copy).

use gfx::{Color, Pixmap};
use std::path::Path;
use zune_jpeg::JpegDecoder;
use zune_jpeg::zune_core::{bytestream::ZCursor, colorspace::ColorSpace, options::DecoderOptions};

const THUMBNAIL_WIDTH: usize = 240;
const BLUR_RADIUS: usize = 3;
const BLUR_PASSES: usize = 3;
const BRIGHTNESS_PERCENT: u32 = 55;
const FRACTION_BITS: u32 = 8;

type Rgb = [u8; 3];

struct Image {
    width: usize,
    height: usize,
    pixels: Vec<Rgb>,
}

pub struct Backdrop {
    color: Color,
    thumbnail: Option<Image>,
}

impl Backdrop {
    pub fn solid(color: Color) -> Self {
        Self { color, thumbnail: None }
    }

    /// The greeter's flat dark grey.
    pub fn greeter() -> Self {
        Self::solid(crate::theme::greeter_background())
    }

    /// Blurred wallpaper; falls back to the flat colour when the file cannot be decoded.
    pub fn wallpaper(path: Option<&Path>) -> Self {
        let thumbnail = path.and_then(load).map(|image| {
            let mut small = shrink(&image, THUMBNAIL_WIDTH);
            for _ in 0..BLUR_PASSES {
                small = blur(&small);
            }
            dim(small)
        });
        Self { color: crate::theme::greeter_background(), thumbnail }
    }

    /// Fills `target`, cropping the wallpaper to cover it.
    pub fn paint(&self, target: &mut Pixmap) {
        let Some(image) = &self.thumbnail else { return target.fill(self.color) };
        stretch_cover(image, target);
    }
}

fn load(path: &Path) -> Option<Image> {
    let data = std::fs::read(path).ok()?;
    if data.starts_with(b"\x89PNG") {
        let pixmap = Pixmap::decode_png(&data).ok()?;
        let pixels = pixmap.data().chunks_exact(4).map(|px| [px[0], px[1], px[2]]).collect();
        return Some(Image { width: pixmap.width() as usize, height: pixmap.height() as usize, pixels });
    }
    let options = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGB);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(data.as_slice()), options);
    let bytes = decoder.decode().ok()?;
    let info = decoder.info()?;
    let pixels = bytes.chunks_exact(3).map(|px| [px[0], px[1], px[2]]).collect();
    Some(Image { width: info.width as usize, height: info.height as usize, pixels })
}

fn average(pixels: impl Iterator<Item = Rgb>) -> Rgb {
    let (sum, count) = pixels.fold(([0u32; 3], 0u32), |(sum, count), px| {
        ([sum[0] + px[0] as u32, sum[1] + px[1] as u32, sum[2] + px[2] as u32], count + 1)
    });
    sum.map(|channel| (channel / count.max(1)) as u8)
}

fn shrink(image: &Image, target_width: usize) -> Image {
    let width = target_width.min(image.width).max(1);
    let height = (image.height * width / image.width.max(1)).max(1);
    let span = |index: usize, from: usize, to: usize| (index * from / to)..((index + 1) * from / to).max(index * from / to + 1);
    let pixels = (0..height)
        .flat_map(|y| (0..width).map(move |x| (x, y)))
        .map(|(x, y)| {
            let columns = span(x, image.width, width);
            average(span(y, image.height, height).flat_map(|row| image.pixels[row * image.width..][columns.clone()].iter().copied()))
        })
        .collect();
    Image { width, height, pixels }
}

/// One separable box blur pass.
fn blur(image: &Image) -> Image {
    let Image { width, height, .. } = *image;
    let window = |center: usize, limit: usize| center.saturating_sub(BLUR_RADIUS)..(center + BLUR_RADIUS + 1).min(limit);
    let horizontal: Vec<Rgb> = (0..width * height)
        .map(|i| average(image.pixels[i - i % width..][window(i % width, width)].iter().copied()))
        .collect();
    let pixels = (0..width * height)
        .map(|i| average(window(i / width, height).map(|row| horizontal[row * width + i % width])))
        .collect();
    Image { width, height, pixels }
}

fn dim(mut image: Image) -> Image {
    for pixel in &mut image.pixels {
        *pixel = pixel.map(|channel| (channel as u32 * BRIGHTNESS_PERCENT / 100) as u8);
    }
    image
}

/// For each target position: the two source indices to mix and the weight of the second (fixed point).
fn sample_positions(target: usize, source: usize, step: f32) -> Vec<(usize, usize, u32)> {
    let offset = (source as f32 - target as f32 * step) / 2.0;
    (0..target)
        .map(|i| {
            let position = (offset + (i as f32 + 0.5) * step - 0.5).clamp(0.0, (source - 1) as f32);
            let first = position as usize;
            let weight = ((position - first as f32) * (1 << FRACTION_BITS) as f32) as u32;
            (first, (first + 1).min(source - 1), weight)
        })
        .collect()
}

fn mix(a: Rgb, b: Rgb, weight: u32) -> Rgb {
    let one = 1 << FRACTION_BITS;
    std::array::from_fn(|c| ((a[c] as u32 * (one - weight) + b[c] as u32 * weight) >> FRACTION_BITS) as u8)
}

/// Bilinear upscale with "cover" cropping into an opaque RGBA pixmap.
fn stretch_cover(image: &Image, target: &mut Pixmap) {
    let (width, height) = (target.width() as usize, target.height() as usize);
    let step = (image.width as f32 / width as f32).min(image.height as f32 / height as f32);
    let columns = sample_positions(width, image.width, step);
    let rows = sample_positions(height, image.height, step);
    for (line, &(top, bottom, vertical)) in target.data_mut().chunks_exact_mut(width * 4).zip(&rows) {
        let (upper, lower) = (&image.pixels[top * image.width..], &image.pixels[bottom * image.width..]);
        for (pixel, &(left, right, horizontal)) in line.chunks_exact_mut(4).zip(&columns) {
            let color = mix(mix(upper[left], upper[right], horizontal), mix(lower[left], lower[right], horizontal), vertical);
            pixel.copy_from_slice(&[color[0], color[1], color[2], u8::MAX]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uniform_image_stays_uniform_and_covers_the_target() {
        let image = Image { width: 8, height: 4, pixels: vec![[100, 50, 20]; 32] };
        let mut target = Pixmap::new(30, 50).unwrap();
        stretch_cover(&blur(&shrink(&image, 4)), &mut target);
        assert!(target.data().chunks_exact(4).all(|px| px == [100, 50, 20, 255]));
    }
}
