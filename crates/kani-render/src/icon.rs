// SPDX-License-Identifier: AGPL-3.0-only
//! Freedesktop icon-theme lookup used by `IconImage` / `Quickshell.iconPath`.
//!
//! Scans the configured XDG icon directories (all installed themes, preferring
//! exact size matches and scalable SVG assets) without requiring Qt or an icon
//! cache helper. A lazily built filename index keeps repeated lookups cheap.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock, RwLock};

const ICON_EXTENSIONS: &[&str] = &["svg", "png", "webp", "jpg", "jpeg", "xpm"];

#[derive(Default, Clone)]
struct IconIndex {
    by_stem: HashMap<String, Vec<PathBuf>>,
}

/// Icon theme search configuration.
pub struct IconTheme {
    search_paths: Vec<PathBuf>,
    preferred_themes: Vec<String>,
    // `RwLock` (not `RefCell`) so the process-wide default theme can be
    // shared across threads; the index itself is built once under write lock.
    index: RwLock<Option<IconIndex>>,
}

impl std::fmt::Debug for IconTheme {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IconTheme")
            .field("search_paths", &self.search_paths)
            .field("preferred_themes", &self.preferred_themes)
            .finish()
    }
}

impl Default for IconTheme {
    fn default() -> Self {
        Self::new()
    }
}

impl IconTheme {
    /// Creates a theme search using standard XDG locations.
    pub fn new() -> Self {
        Self {
            search_paths: default_icon_search_paths(),
            preferred_themes: Vec::new(),
            index: RwLock::new(None),
        }
    }

    /// Creates a theme search restricted to explicit directories.
    pub fn with_search_paths<I, P>(paths: I) -> Self
    where
        I: IntoIterator<Item = P>,
        P: Into<PathBuf>,
    {
        Self {
            search_paths: paths.into_iter().map(Into::into).collect(),
            preferred_themes: Vec::new(),
            index: RwLock::new(None),
        }
    }

    pub fn search_paths(&self) -> &[PathBuf] {
        &self.search_paths
    }

    pub fn add_search_path(&mut self, path: impl Into<PathBuf>) {
        let path = path.into();
        if !self.search_paths.contains(&path) {
            self.search_paths.push(path);
            if let Ok(mut index) = self.index.write() {
                *index = None;
            }
        }
    }

    /// Sets preferred theme names (for example `["Papirus", "hicolor"]`).
    pub fn set_preferred_themes<I, S>(&mut self, themes: I)
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.preferred_themes = themes.into_iter().map(Into::into).collect();
        if let Ok(mut index) = self.index.write() {
            *index = None;
        }
    }

    pub fn preferred_themes(&self) -> &[String] {
        &self.preferred_themes
    }

    /// Clears the cached filename index (call after installing new icons).
    pub fn refresh(&self) {
        if let Ok(mut index) = self.index.write() {
            *index = None;
        }
    }

    /// Snapshot of the lazily built filename index. The index is built once
    /// under write lock; subsequent calls take a read snapshot (clone of
    /// the stem map is small compared with a filesystem rescan).
    fn ensure_index(&self) -> Option<IconIndex> {
        if let Ok(index) = self.index.read() {
            if let Some(built) = index.as_ref() {
                return Some(built.clone());
            }
        }
        let mut built = IconIndex::default();
        for root in &self.search_paths {
            collect_icons(root, 0, &mut built.by_stem);
        }
        if let Ok(mut slot) = self.index.write() {
            if slot.is_none() {
                *slot = Some(built.clone());
            }
        }
        Some(built)
    }

    /// Finds an icon path by name, preferring one matching `size` pixels.
    pub fn find_icon(&self, name: &str, size: u32) -> Option<PathBuf> {
        let name = name.trim();
        if name.is_empty() {
            return None;
        }
        if let Some(rest) = name.strip_prefix("file://") {
            let path = if rest.starts_with('/') {
                PathBuf::from(rest)
            } else {
                PathBuf::from(format!("/{rest}"))
            };
            return path.is_file().then_some(path);
        }
        let direct = Path::new(name);
        if direct.is_absolute() || name.contains('/') {
            return direct.is_file().then(|| direct.to_path_buf());
        }
        let (stem, explicit_ext) = match name.rsplit_once('.') {
            Some((stem, ext))
                if ICON_EXTENSIONS
                    .iter()
                    .any(|known| known.eq_ignore_ascii_case(ext)) =>
            {
                (stem, Some(ext.to_ascii_lowercase()))
            }
            _ => (name, None),
        };
        let index_owned = self.ensure_index()?;
        let index: &IconIndex = &index_owned;
        let candidates = index.by_stem.get(stem).or_else(|| {
            // Case-insensitive fallback for themes with mixed-case names.
            index
                .by_stem
                .iter()
                .find(|(key, _)| key.eq_ignore_ascii_case(stem))
                .map(|(_, paths)| paths)
        })?;
        candidates
            .iter()
            .filter(|path| match &explicit_ext {
                Some(ext) => path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case(ext)),
                None => true,
            })
            .min_by_key(|path| icon_score(path, &self.preferred_themes, size))
            .cloned()
    }

    pub fn has_icon(&self, name: &str) -> bool {
        self.find_icon(name, 48).is_some()
    }

    /// Resolves a themed icon, optionally falling back to a direct path.
    pub fn icon_path(&self, name: &str, size: u32, check: bool) -> Option<String> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return None;
        }
        if let Some(found) = self.find_icon(trimmed, size) {
            return Some(found.to_string_lossy().into_owned());
        }
        if !check {
            if trimmed.starts_with('/') || trimmed.starts_with("file://") {
                return Some(trimmed.to_string());
            }
            // Bare names only resolve through the theme when `check` is true.
            return None;
        }
        None
    }
}

/// Standard XDG icon search directories from the process environment.
pub fn default_icon_search_paths() -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = Vec::new();
    let mut push = |path: PathBuf| {
        if !path.as_os_str().is_empty() && !paths.contains(&path) {
            paths.push(path);
        }
    };
    if let Some(home) = std::env::var_os("HOME") {
        let home = PathBuf::from(home);
        push(home.join(".local/share/icons"));
        push(home.join(".icons"));
    }
    if let Some(data_home) = std::env::var_os("XDG_DATA_HOME") {
        push(PathBuf::from(data_home).join("icons"));
    }
    if let Some(dirs) = std::env::var_os("XDG_DATA_DIRS") {
        for dir in std::env::split_paths(&dirs) {
            push(dir.join("icons"));
        }
    } else {
        push(PathBuf::from("/usr/local/share/icons"));
        push(PathBuf::from("/usr/share/icons"));
    }
    if let Some(custom) = std::env::var_os("KANI_ICON_THEME_PATH") {
        for dir in std::env::split_paths(&custom) {
            push(dir);
        }
    }
    paths
}

fn collect_icons(dir: &Path, depth: u32, out: &mut HashMap<String, Vec<PathBuf>>) {
    if depth > 8 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            collect_icons(&path, depth + 1, out);
        } else if file_type.is_file() || file_type.is_symlink() {
            let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
                continue;
            };
            if !ICON_EXTENSIONS
                .iter()
                .any(|known| known.eq_ignore_ascii_case(ext))
            {
                continue;
            }
            if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
                out.entry(stem.to_string()).or_default().push(path);
            }
        }
    }
}

fn icon_score(path: &Path, preferred_themes: &[String], size: u32) -> (i64, i64, i64, String) {
    let text = path.to_string_lossy();
    let lower = text.to_ascii_lowercase();
    let mut size_score = -1000i64;
    // Directory components such as 48x48, 48, scalable, symbolic.
    for component in path.components() {
        let comp = component.as_os_str().to_string_lossy();
        let lower_comp = comp.to_ascii_lowercase();
        if lower_comp == "scalable" {
            size_score = size_score.max(120);
        } else if lower_comp == "symbolic" {
            size_score = size_score.max(20);
        } else if let Some((w, h)) = lower_comp.split_once('x') {
            if let (Ok(w), Ok(h)) = (w.parse::<i64>(), h.parse::<i64>()) {
                let target = size.max(1) as i64;
                let distance = (w - target).abs() + (h - target).abs();
                let score = 300 - distance * 4;
                size_score = size_score.max(score);
            }
        } else if let Ok(n) = lower_comp.parse::<i64>() {
            let target = size.max(1) as i64;
            let score = 250 - (n - target).abs() * 4;
            size_score = size_score.max(score);
        }
    }
    let theme_score = preferred_themes
        .iter()
        .position(|theme| lower.contains(&theme.to_ascii_lowercase()))
        .map(|index| 1000 - index as i64 * 100)
        .unwrap_or(0);
    let ext_score = match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .as_deref()
    {
        Some("svg") => 30,
        Some("png") => 25,
        Some("webp") => 15,
        Some("jpg") | Some("jpeg") => 10,
        Some("xpm") => 5,
        _ => 0,
    };
    // Higher tuple sorts earlier via min_by_key using negation below.
    (
        -(theme_score + size_score + ext_score),
        -(size_score),
        lower.matches("/hicolor/").count() as i64,
        text.into_owned(),
    )
}

/// Process-wide default theme. The filename index is built once (lazily, on
/// first lookup) and shared by every caller; previously each
/// [`find_theme_icon`] call constructed a fresh [`IconTheme`] and rescanned
/// every XDG icon directory recursively, which cost ~1 s per scene rebuild
/// with dozens of `IconImage` objects.
fn default_theme() -> &'static IconTheme {
    static THEME: OnceLock<IconTheme> = OnceLock::new();
    THEME.get_or_init(IconTheme::new)
}

/// Convenience helper using standard XDG icon search paths.
pub fn find_theme_icon(name: &str, size: u32) -> Option<PathBuf> {
    default_theme().find_icon(name, size)
}

/// Icon lookup result cache keyed by `(name, size)`, shared process-wide.
/// Negative results are cached too: a missing icon would otherwise rescan
/// the (externally built) index on every scene rebuild.
fn icon_result_cache() -> &'static Mutex<HashMap<(String, u32), Option<PathBuf>>> {
    static CACHE: OnceLock<Mutex<HashMap<(String, u32), Option<PathBuf>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Cached [`find_theme_icon`] for hot scene-building paths. Returns the same
/// result as [`find_theme_icon`]; the shared theme index makes the first
/// lookup for a name pay the directory scan once.
pub fn find_theme_icon_cached(name: &str, size: u32) -> Option<PathBuf> {
    let key = (name.to_string(), size);
    if let Ok(cache) = icon_result_cache().lock() {
        if let Some(found) = cache.get(&key) {
            return found.clone();
        }
    }
    let found = find_theme_icon(name, size);
    if let Ok(mut cache) = icon_result_cache().lock() {
        cache.insert(key, found.clone());
    }
    found
}

/// Drop cached icon results and the shared theme index (for example after
/// installing new icons at runtime). Next lookups rescan.
pub fn refresh_icon_caches() {
    if let Ok(mut cache) = icon_result_cache().lock() {
        cache.clear();
    }
    default_theme().refresh();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "kani-render-icon-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn finds_icon_preferring_exact_size_and_svg() {
        let dir = temp_dir("theme");
        let hicolor = dir.join("hicolor");
        std::fs::create_dir_all(hicolor.join("16x16/apps")).unwrap();
        std::fs::create_dir_all(hicolor.join("48x48/apps")).unwrap();
        let small = hicolor.join("16x16/apps/test.png");
        let exact = hicolor.join("48x48/apps/test.svg");
        std::fs::write(&small, b"x").unwrap();
        std::fs::write(&exact, b"x").unwrap();
        let mut theme = IconTheme::with_search_paths([dir.clone()]);
        theme.set_preferred_themes(["hicolor"]);
        let found = theme.find_icon("test", 48).unwrap();
        assert_eq!(found, exact);
        assert!(theme.has_icon("test"));
        assert!(!theme.has_icon("missing"));
        // Direct paths work too.
        let direct = theme.find_icon(&exact.to_string_lossy(), 48).unwrap();
        assert_eq!(direct, exact);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
