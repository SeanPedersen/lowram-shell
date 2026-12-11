//! A cached app icon is reloaded once its file changes; misses are retried.

use gfx::{AppIcons, Pixmap};
use std::path::Path;
use std::time::{Duration, SystemTime};
use tiny_skia::Color;

const SIZE: u32 = 8;

fn write_icon(path: &Path, color: Color, modified: SystemTime) {
    let mut pixmap = Pixmap::new(SIZE, SIZE).unwrap();
    pixmap.fill(color);
    pixmap.save_png(path).unwrap();
    std::fs::File::options().write(true).open(path).unwrap().set_modified(modified).unwrap();
}

fn first_pixel(icons: &mut AppIcons, name: &str) -> Option<[u8; 4]> {
    icons.ensure(name, SIZE);
    icons.get(name, SIZE).map(|icon| icon.data()[..4].try_into().unwrap())
}

#[test]
fn revalidate_picks_up_changed_and_new_files() {
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join("revalidate.png");
    let _ = std::fs::remove_file(&path);
    let name = path.to_str().unwrap();
    let mut icons = AppIcons::new();
    assert_eq!(first_pixel(&mut icons, name), None);

    let installed = SystemTime::UNIX_EPOCH + Duration::from_secs(1);
    write_icon(&path, Color::BLACK, installed);
    icons.revalidate();
    assert_eq!(first_pixel(&mut icons, name), Some([0, 0, 0, 255]));

    write_icon(&path, Color::WHITE, installed + Duration::from_secs(1));
    assert_eq!(first_pixel(&mut icons, name), Some([0, 0, 0, 255]));
    icons.revalidate();
    assert_eq!(first_pixel(&mut icons, name), Some([255; 4]));
}
