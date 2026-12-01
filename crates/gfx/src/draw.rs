//! Geometry and shape primitives.

use tiny_skia::{Color, FillRule, FilterQuality, Paint, PathBuilder, Pattern, Pixmap, SpreadMode, Stroke, Transform};

/// Fixed-point scale (8 fractional bits) for the integer blend of the scanline fill.
const FIXED_SHIFT: u32 = 8;
const FIXED_ONE: u32 = 1 << FIXED_SHIFT;

/// Control-point distance that makes a cubic Bézier approximate a quarter circle.
const QUARTER_CIRCLE_KAPPA: f32 = 0.552_284_75;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Area {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Area {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px < self.x + self.w && py >= self.y && py < self.y + self.h
    }

    pub fn inset(&self, amount: f32) -> Self {
        Self::new(self.x + amount, self.y + amount, self.w - 2.0 * amount, self.h - 2.0 * amount)
    }

    pub fn center_x(&self) -> f32 {
        self.x + self.w / 2.0
    }

    pub fn center_y(&self) -> f32 {
        self.y + self.h / 2.0
    }

    pub fn scaled(&self, factor: f32) -> Self {
        Self::new(self.x * factor, self.y * factor, self.w * factor, self.h * factor)
    }
}

fn rounded_path(area: Area, radius: f32) -> Option<tiny_skia::Path> {
    let r = radius.min(area.w / 2.0).min(area.h / 2.0).max(0.0);
    let k = r * QUARTER_CIRCLE_KAPPA;
    let (x0, y0, x1, y1) = (area.x, area.y, area.x + area.w, area.y + area.h);
    let mut b = PathBuilder::new();
    b.move_to(x0 + r, y0);
    b.line_to(x1 - r, y0);
    b.cubic_to(x1 - r + k, y0, x1, y0 + r - k, x1, y0 + r);
    b.line_to(x1, y1 - r);
    b.cubic_to(x1, y1 - r + k, x1 - r + k, y1, x1 - r, y1);
    b.line_to(x0 + r, y1);
    b.cubic_to(x0 + r - k, y1, x0, y1 - r + k, x0, y1 - r);
    b.line_to(x0, y0 + r);
    b.cubic_to(x0, y0 + r - k, x0 + r - k, y0, x0 + r, y0);
    b.close();
    b.finish()
}

fn paint(color: Color) -> Paint<'static> {
    let mut p = Paint::default();
    p.set_color(color);
    p.anti_alias = true;
    p
}

pub fn fill_rounded(pm: &mut Pixmap, area: Area, radius: f32, color: Color) {
    if color.alpha() <= 0.0 {
        return;
    }
    if radius <= 0.0 {
        return fill_rect(pm, area, color);
    }
    fill_rounded_scanline(pm, area, radius, color);
}

/// Rounded rectangle without path rasterisation: exact edge coverage on straight sides and a
/// distance-based coverage in the corner squares, blended source-over straight into the pixels
/// (several times faster than tiny-skia's generic anti-aliased path fill for big cards).
fn fill_rounded_scanline(pm: &mut Pixmap, area: Area, radius: f32, color: Color) {
    let (width, height) = (pm.width() as i32, pm.height() as i32);
    let (x0, y0, x1, y1) = (area.x, area.y, area.x + area.w, area.y + area.h);
    let r = radius.min(area.w / 2.0).min(area.h / 2.0);
    let first_x = (x0.floor() as i32).max(0);
    let last_x = (x1.ceil() as i32).min(width);
    let first_y = (y0.floor() as i32).max(0);
    let last_y = (y1.ceil() as i32).min(height);
    // Fully outside the pixmap (e.g. layout of a larger window): `clamp` below would panic.
    if first_x >= last_x || first_y >= last_y {
        return;
    }
    let source = [color.red() * 255.0, color.green() * 255.0, color.blue() * 255.0, 255.0];
    let alpha = color.alpha();
    let data = pm.data_mut();
    // Pixels between the corner zones only depend on the row's vertical coverage.
    let span_start = ((x0 + r).ceil() as i32).clamp(first_x, last_x);
    let span_end = ((x1 - r).floor() as i32).clamp(span_start, last_x);
    for py in first_y..last_y {
        let cover_y = (y1.min(py as f32 + 1.0) - y0.max(py as f32)).clamp(0.0, 1.0);
        let center_y = py as f32 + 0.5;
        let corner_y = if center_y < y0 + r { Some(y0 + r) } else if center_y > y1 - r { Some(y1 - r) } else { None };
        let row = (py * width) as usize * 4;
        let mut blend_pixel_at = |px: i32| {
            let mut coverage = cover_y * (x1.min(px as f32 + 1.0) - x0.max(px as f32)).clamp(0.0, 1.0);
            if let Some(corner_center_y) = corner_y {
                let center_x = px as f32 + 0.5;
                let corner_center_x = if center_x < x0 + r { Some(x0 + r) } else if center_x > x1 - r { Some(x1 - r) } else { None };
                if let Some(corner_center_x) = corner_center_x {
                    let distance = (center_x - corner_center_x).hypot(center_y - corner_center_y);
                    coverage *= (r - distance + 0.5).clamp(0.0, 1.0);
                }
            }
            let weight = coverage * alpha;
            if weight <= 0.0 {
                return;
            }
            let keep = 1.0 - weight;
            let index = row + px as usize * 4;
            for (dst, src) in data[index..index + 4].iter_mut().zip(source) {
                *dst = (src * weight + *dst as f32 * keep + 0.5).min(255.0) as u8;
            }
        };
        for px in first_x..span_start {
            blend_pixel_at(px);
        }
        for px in span_end..last_x {
            blend_pixel_at(px);
        }
        let weight = (cover_y * alpha * FIXED_ONE as f32).round() as u32;
        if weight == 0 || span_start >= span_end {
            continue;
        }
        let keep = FIXED_ONE - weight;
        if keep == 0 {
            let solid = source.map(|channel| channel.round() as u8);
            fill_solid(&mut data[row + span_start as usize * 4..row + span_end as usize * 4], solid);
            continue;
        }
        let premultiplied = source.map(|channel| (channel * weight as f32).round() as u32);
        let [red, green, blue, opaque] = premultiplied;
        let mix = |src: u32, dst: u8| ((src + dst as u32 * keep + FIXED_ONE / 2) >> FIXED_SHIFT).min(255) as u8;
        // Backgrounds are mostly uniform, so remember the last input pixel and its blend result.
        let mut last_input = [0u8; 4];
        let mut last_output = [0u8; 4];
        let mut have_last = false;
        for pixel in data[row + span_start as usize * 4..row + span_end as usize * 4].chunks_exact_mut(4) {
            if have_last && pixel == last_input {
                pixel.copy_from_slice(&last_output);
                continue;
            }
            last_input.copy_from_slice(pixel);
            last_output = [mix(red, pixel[0]), mix(green, pixel[1]), mix(blue, pixel[2]), mix(opaque, pixel[3])];
            pixel.copy_from_slice(&last_output);
            have_last = true;
        }
    }
}

/// Fills `span` with one pixel by doubling copies (memcpy speed, no per-pixel loop).
fn fill_solid(span: &mut [u8], pixel: [u8; 4]) {
    let Some(head) = span.get_mut(..4) else { return };
    head.copy_from_slice(&pixel);
    let mut filled = 4;
    while filled < span.len() {
        let chunk = filled.min(span.len() - filled);
        span.copy_within(0..chunk, filled);
        filled += chunk;
    }
}

/// Square-cornered fill; skips path rasterisation (full-width bands and backgrounds).
fn fill_rect(pm: &mut Pixmap, area: Area, color: Color) {
    let Some(rect) = tiny_skia::Rect::from_xywh(area.x, area.y, area.w, area.h) else { return };
    pm.fill_rect(rect, &paint(color), Transform::identity(), None);
}

/// Draws `image` stretched into `area` (pixels), clipped to rounded corners.
pub fn fill_image_rounded(pm: &mut Pixmap, image: &Pixmap, area: Area, radius: f32) {
    let Some(path) = rounded_path(area, radius) else { return };
    let scale_x = area.w / image.width() as f32;
    let scale_y = area.h / image.height() as f32;
    let placement = Transform::from_scale(scale_x, scale_y).post_translate(area.x, area.y);
    let shader = Pattern::new(image.as_ref(), SpreadMode::Pad, FilterQuality::Bicubic, 1.0, placement);
    let paint = Paint { shader, anti_alias: true, ..Paint::default() };
    pm.fill_path(&path, &paint, FillRule::Winding, Transform::identity(), None);
}

/// Strokes centered on the area's edge; pass `area.inset(width / 2.0)` for an inner border.
pub fn stroke_rounded(pm: &mut Pixmap, area: Area, radius: f32, width: f32, color: Color) {
    let Some(path) = rounded_path(area, radius) else { return };
    let stroke = Stroke { width, ..Stroke::default() };
    pm.stroke_path(&path, &paint(color), &stroke, Transform::identity(), None);
}

/// `overlay` composited over the opaque `base`: an opaque colour that draws identically but
/// takes the solid-fill fast path (cards over a uniform window background).
pub fn flatten_over(base: Color, overlay: Color) -> Color {
    let alpha = overlay.alpha();
    let mix = |over: f32, under: f32| over * alpha + under * (1.0 - alpha);
    Color::from_rgba(mix(overlay.red(), base.red()), mix(overlay.green(), base.green()), mix(overlay.blue(), base.blue()), 1.0).unwrap_or(base)
}

pub fn rgba(r: u8, g: u8, b: u8, a: f32) -> Color {
    Color::from_rgba(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, a.clamp(0.0, 1.0))
        .unwrap_or(Color::BLACK)
}

pub fn with_alpha(color: Color, alpha: f32) -> Color {
    Color::from_rgba(color.red(), color.green(), color.blue(), alpha.clamp(0.0, 1.0)).unwrap_or(color)
}

/// Source-over blend of `color` weighted by `coverage` onto one premultiplied RGBA pixel.
pub fn blend_pixel(pixel: &mut [u8], color: Color, coverage: f32) {
    let alpha = coverage * color.alpha();
    if alpha <= 0.0 {
        return;
    }
    let keep = 1.0 - alpha;
    let channels = [color.red(), color.green(), color.blue()];
    for (dst, src) in pixel[..3].iter_mut().zip(channels) {
        *dst = (src * alpha * 255.0 + *dst as f32 * keep).round().min(255.0) as u8;
    }
    pixel[3] = (alpha * 255.0 + pixel[3] as f32 * keep).round().min(255.0) as u8;
}
