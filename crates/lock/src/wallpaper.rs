//! Finds the wallpaper currently on screen by reading the `-i` argument of the running `swaybg`.

use std::path::PathBuf;

const WALLPAPER_PROGRAM: &str = "swaybg";

/// `cmdline` is the NUL-separated argument list from `/proc/<pid>/cmdline`.
fn image_argument(cmdline: &[u8]) -> Option<PathBuf> {
    let mut arguments = cmdline.split(|byte| *byte == 0).map(String::from_utf8_lossy);
    let program = arguments.next()?;
    if program.rsplit('/').next() != Some(WALLPAPER_PROGRAM) {
        return None;
    }
    arguments.find(|argument| argument == "-i" || argument == "--image")?;
    arguments.next().map(|path| PathBuf::from(path.as_ref()))
}

pub fn current() -> Option<PathBuf> {
    let processes = std::fs::read_dir("/proc").ok()?;
    processes
        .flatten()
        .filter_map(|entry| std::fs::read(entry.path().join("cmdline")).ok())
        .find_map(|cmdline| image_argument(&cmdline))
        .filter(|path| path.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_image_of_swaybg_only() {
        assert_eq!(image_argument(b"/usr/bin/swaybg\0-i\0/pics/a b.jpg\0-m\0fit\0"), Some(PathBuf::from("/pics/a b.jpg")));
        assert_eq!(image_argument(b"ffmpeg\0-i\0/pics/a.jpg\0"), None);
    }
}
