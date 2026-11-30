//! Resolves a notification's picture, in spec order: `image-data` hint, `image-path` hint,
//! `app_icon`, then the `desktop-entry` hint as an icon name. Decoded once at `ICON_DECODE_PX`.

use crate::model::Icon;
use crate::theme::{ICON_DECODE_PX, text};
use gfx::{AppIcons, Pixmap, icons};
use std::path::Path;

const FILE_URI_PREFIX: &str = "file://";
const SYMBOLIC_SUFFIX: &str = "-symbolic";
const BITS_PER_SAMPLE: i32 = 8;

/// The `(iiibiiay)` payload of the `image-data` hint.
pub type ImageData = (i32, i32, i32, bool, i32, i32, Vec<u8>);

pub fn from_image_data((width, height, rowstride, _has_alpha, bits, channels, data): ImageData) -> Option<Icon> {
    if bits != BITS_PER_SAMPLE || width <= 0 || height <= 0 || rowstride <= 0 || channels <= 0 {
        return None;
    }
    let pixmap = icons::from_rgba_bytes(width as u32, height as u32, rowstride as usize, channels as usize, &data, ICON_DECODE_PX)?;
    Some(Icon { pixmap, is_image: true })
}

fn percent_decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let hex = bytes.get(index + 1..index + 3).and_then(|pair| std::str::from_utf8(pair).ok());
        match (bytes[index], hex.and_then(|pair| u8::from_str_radix(pair, 16).ok())) {
            (b'%', Some(byte)) => {
                decoded.push(byte);
                index += 3;
            }
            (byte, _) => {
                decoded.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

/// A file path, `file://` URI or icon-theme name.
pub fn from_reference(reference: &str, is_image: bool) -> Option<Icon> {
    let reference = reference.trim();
    if reference.is_empty() {
        return None;
    }
    let path = reference.strip_prefix(FILE_URI_PREFIX).map(percent_decode);
    let target = path.as_deref().unwrap_or(reference);
    if target.starts_with('/') {
        let pixmap = icons::load_image(Path::new(target), ICON_DECODE_PX)?;
        return Some(Icon { pixmap, is_image });
    }
    let mut theme = AppIcons::new();
    theme.ensure(target, ICON_DECODE_PX);
    let mut pixmap: Pixmap = theme.get(target, ICON_DECODE_PX)?.clone();
    if target.ends_with(SYMBOLIC_SUFFIX) {
        icons::tint(&mut pixmap, text());
    }
    Some(Icon { pixmap, is_image: false })
}

pub fn resolve(image_data: Option<ImageData>, image_path: Option<&str>, app_icon: &str, desktop_entry: Option<&str>) -> Option<Icon> {
    image_data
        .and_then(from_image_data)
        .or_else(|| image_path.and_then(|path| from_reference(path, true)))
        .or_else(|| from_reference(app_icon, false))
        .or_else(|| desktop_entry.and_then(|entry| from_reference(entry, false)))
}

#[cfg(test)]
mod tests {
    use super::percent_decode;

    #[test]
    fn decodes_file_uri_escapes() {
        assert_eq!(percent_decode("/home/a%20b/c.png"), "/home/a b/c.png");
        assert_eq!(percent_decode("100%"), "100%");
    }
}
