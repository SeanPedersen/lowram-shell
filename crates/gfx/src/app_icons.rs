//! Application icon lookup (icon theme dirs, hicolor, pixmaps) with a per-size cache.

use crate::icons::load_image;
use tiny_skia::Pixmap;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

const THEMES: [&str; 2] = ["Papirus-Dark", "hicolor"];
const SIZE_DIRS: [u32; 11] = [16, 22, 24, 32, 42, 48, 64, 96, 128, 192, 256];
const LARGE_SIZE_DIRS: [u32; 2] = [512, 1024];
const EXTENSIONS: [&str; 2] = ["svg", "png"];
const SYMBOLIC_DIR: &str = "symbolic";

pub struct AppIcons {
    roots: Vec<PathBuf>,
    cache: HashMap<(String, u32), Option<Pixmap>>,
}

fn icon_roots() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let mut bases: Vec<PathBuf> = home.iter().map(|h| h.join(".local/share/icons")).collect();
    bases.push(PathBuf::from("/usr/share/icons"));
    let mut roots = Vec::new();
    for theme in THEMES {
        roots.extend(bases.iter().map(|base| base.join(theme)));
    }
    roots
}

/// Raster sizes ordered from the smallest one that is still at least `target_px`.
fn raster_sizes(target_px: u32) -> Vec<u32> {
    let mut sizes: Vec<u32> = SIZE_DIRS.iter().chain(LARGE_SIZE_DIRS.iter()).copied().collect();
    sizes.sort_by_key(|&size| (size < target_px, size.abs_diff(target_px)));
    sizes
}

fn find_in_root(root: &Path, name: &str, target_px: u32) -> Option<PathBuf> {
    let mut dirs: Vec<String> = vec!["scalable".to_owned()];
    dirs.extend(raster_sizes(target_px).into_iter().map(|size| format!("{size}x{size}")));
    dirs.push(SYMBOLIC_DIR.to_owned());
    for category in ["apps", ""] {
        for dir in &dirs {
            for ext in EXTENSIONS {
                let path = root.join(dir).join(category).join(format!("{name}.{ext}"));
                if path.is_file() {
                    return Some(path);
                }
            }
        }
    }
    None
}

impl AppIcons {
    pub fn new() -> Self {
        Self { roots: icon_roots(), cache: HashMap::new() }
    }

    fn locate(&self, name: &str, target_px: u32) -> Option<PathBuf> {
        if name.starts_with('/') {
            return Some(PathBuf::from(name)).filter(|path| path.is_file());
        }
        let in_theme = self.roots.iter().find_map(|root| find_in_root(root, name, target_px));
        in_theme.or_else(|| {
            EXTENSIONS
                .iter()
                .map(|ext| PathBuf::from("/usr/share/pixmaps").join(format!("{name}.{ext}")))
                .find(|path| path.is_file())
        })
    }

    pub fn ensure(&mut self, name: &str, size_px: u32) {
        let key = (name.to_owned(), size_px);
        if self.cache.contains_key(&key) {
            return;
        }
        let image = self.locate(name, size_px).and_then(|path| load_image(&path, size_px));
        self.cache.insert(key, image);
    }

    pub fn get(&self, name: &str, size_px: u32) -> Option<&Pixmap> {
        self.cache.get(&(name.to_owned(), size_px)).and_then(Option::as_ref)
    }
}
