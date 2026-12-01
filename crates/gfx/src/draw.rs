//! Geometry and shape primitives.

use tiny_skia::{Color, FillRule, FilterQuality, Paint, PathBuilder, Pattern, Pixmap, SpreadMode, Stroke, Transform};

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
    if radius <= 0.0 {
        return fill_rect(pm, area, color);
    }
    let Some(path) = rounded_path(area, radius) else { return };
    pm.fill_path(&path, &paint(color), FillRule::Winding, Transform::identity(), None);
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
