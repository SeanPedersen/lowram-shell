//! Application icon lookup (icon theme dirs, hicolor, pixmaps) with a per-size cache.
//! Cached icons remember their source file, so `revalidate` can drop the outdated ones without
//! watching the icon dirs or repeating the theme lookup.

use crate::icons::load_image;
use tiny_skia::Pixmap;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

const THEMES: [&str; 2] = ["Papirus-Dark", "hicolor"];
const SIZE_DIRS: [u32; 11] = [16, 22, 24, 32, 42, 48, 64, 96, 128, 192, 256];
const LARGE_SIZE_DIRS: [u32; 2] = [512, 1024];
const EXTENSIONS: [&str; 2] = ["svg", "png"];
const SYMBOLIC_DIR: &str = "symbolic";

struct Source {
    path: PathBuf,
    modified: Option<SystemTime>,
}

struct CachedIcon {
    /// `None` when the lookup found no file.
    source: Option<Source>,
    image: Option<Pixmap>,
}

impl CachedIcon {
    /// Misses are never current, so icons installed later are found.
    fn is_current(&self) -> bool {
        self.source.as_ref().is_some_and(|source| modification_time(&source.path) == source.modified)
    }
}

pub struct AppIcons {
    roots: Vec<PathBuf>,
    cache: HashMap<(String, u32), CachedIcon>,
}

fn modification_time(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|meta| meta.modified()).ok()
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
        // Stamped before reading: a write racing with the load is caught by the next revalidation.
        let source = self.locate(name, size_px).map(|path| Source { modified: modification_time(&path), path });
        let image = source.as_ref().and_then(|source| load_image(&source.path, size_px));
        self.cache.insert(key, CachedIcon { source, image });
    }

    /// Forgets icons whose file changed or vanished, and earlier misses; `ensure` reloads them.
    pub fn revalidate(&mut self) {
        self.cache.retain(|_, icon| icon.is_current());
    }

    pub fn get(&self, name: &str, size_px: u32) -> Option<&Pixmap> {
        self.cache.get(&(name.to_owned(), size_px)).and_then(|icon| icon.image.as_ref())
    }
}
