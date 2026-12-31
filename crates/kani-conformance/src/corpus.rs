//! Discovery and parsing of QML corpora (Kani and Kabuto Shell).

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Directory names that are never part of a source corpus.
pub const DEFAULT_SKIPPED_DIRS: &[&str] = &[
    "target",
    "dist",
    ".git",
    "node_modules",
    "tmp",
];

/// Extra directories excluded from the Kabuto Shell corpus (test fixtures and
/// documentation snippets are not part of the installed shell).
pub const KABUTO_SKIPPED_DIRS: &[&str] = &["tests", "docs", "docs-test"];

/// A QML file discovered under a corpus root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CorpusFile {
    /// Path on disk.
    pub absolute: PathBuf,
    /// Path relative to the corpus root, using `/` separators.
    pub relative: String,
}

/// A single parse failure.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParseFailure {
    pub file: String,
    pub error: String,
}

/// Outcome of parsing a corpus.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParseReport {
    pub label: String,
    pub files_scanned: usize,
    pub failures: Vec<ParseFailure>,
}

impl ParseReport {
    pub fn is_ok(&self) -> bool {
        self.failures.is_empty()
    }
}

/// Result of resolving the default Kabuto Shell corpus root.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CorpusRoot {
    Found(PathBuf),
    Missing(PathBuf),
}

/// Resolve the Kabuto Shell checkout root.
///
/// Order: `QML_SYNTAX_KABUTO_ROOT`, sibling of the Kani workspace, then the
/// historical development path.
pub fn kabuto_root() -> PathBuf {
    if let Some(explicit) = std::env::var_os("QML_SYNTAX_KABUTO_ROOT") {
        return PathBuf::from(explicit);
    }
    let kani = kani_root();
    if let Some(parent) = kani.parent() {
        let sibling = parent.join("kabuto-shell");
        if sibling.is_dir() {
            return sibling;
        }
    }
    PathBuf::from("/home/lerit/Documentos/GitHub/kabuto-shell")
}

/// Locate the Kabuto root without failing when the checkout is absent.
pub fn locate_kabuto_root() -> CorpusRoot {
    let path = kabuto_root();
    if path.is_dir() {
        CorpusRoot::Found(path)
    } else {
        CorpusRoot::Missing(path)
    }
}

/// Root of the Kani workspace containing this crate.
pub fn kani_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("crates/kani-conformance lives inside the Kani workspace")
        .to_path_buf()
}

/// Recursively collect `.qml` files under `root`.
///
/// `DEFAULT_SKIPPED_DIRS` are always skipped; `extra_skipped` adds names on
/// top (for example `tests`, `docs` for the Kabuto shell corpus). Results are
/// sorted by relative path so callers are deterministic.
pub fn collect_qml_files(
    root: &Path,
    extra_skipped: &[&str],
) -> std::io::Result<Vec<CorpusFile>> {
    let mut files = Vec::new();
    collect_into(root, root, extra_skipped, &mut files)?;
    files.sort_by(|a, b| a.relative.cmp(&b.relative));
    Ok(files)
}

fn collect_into(
    root: &Path,
    dir: &Path,
    extra_skipped: &[&str],
    out: &mut Vec<CorpusFile>,
) -> std::io::Result<()> {
    let entries = fs::read_dir(dir)?;
    let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    paths.sort();
    for path in paths {
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        if path.is_dir() {
            if DEFAULT_SKIPPED_DIRS.contains(&name.as_str()) || extra_skipped.contains(&name.as_str())
            {
                continue;
            }
            collect_into(root, &path, extra_skipped, out)?;
        } else if path.extension().is_some_and(|ext| ext == "qml") {
            let relative = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .components()
                .map(|part| part.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            out.push(CorpusFile {
                absolute: path,
                relative,
            });
        }
    }
    Ok(())
}

/// Parse every `.qml` file under `root`, collecting failures instead of
/// aborting on the first error.
pub fn parse_corpus(root: &Path, label: &str, extra_skipped: &[&str]) -> std::io::Result<ParseReport> {
    let files = collect_qml_files(root, extra_skipped)?;
    let mut failures = Vec::new();
    for file in &files {
        if let Err(error) = qml_syntax::parse_file(&file.absolute) {
            failures.push(ParseFailure {
                file: file.relative.clone(),
                error: error.to_string(),
            });
        }
    }
    failures.sort_by(|a, b| a.file.cmp(&b.file));
    Ok(ParseReport {
        label: label.to_string(),
        files_scanned: files.len(),
        failures,
    })
}
