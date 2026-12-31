// SPDX-License-Identifier: AGPL-3.0-only
//! Binary, bundle and source footprint measurements.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

/// Documented historical Qt bundle size (58 MiB) used when no local archive is
/// present. The CLI marks the source explicitly in the report.
pub const DOCUMENTED_QT_BUNDLE_BYTES: u64 = 58 * 1024 * 1024;

/// Filesystem and dynamic-linking footprint of the `Kani` binary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BinaryFootprint {
    pub path: String,
    pub present: bool,
    pub size_bytes: u64,
    pub ldd_available: bool,
    pub ldd_dependency_count: usize,
    pub ldd_libraries: Vec<String>,
    pub has_qt: bool,
    pub qt_libraries: Vec<String>,
}

/// Reference size of the old Qt bundle.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QtBundleReference {
    pub bytes: u64,
    pub source: String,
    pub path: Option<String>,
}

/// Workspace source-size summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceFootprint {
    pub workspace_root: String,
    pub crates: usize,
    pub rust_files: usize,
    pub rust_lines: usize,
    pub qml_files: usize,
    pub qml_lines: usize,
    pub wgsl_files: usize,
    pub wgsl_lines: usize,
    pub total_source_files: usize,
    pub total_source_lines: usize,
}

/// Footprint benchmark section.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FootprintSection {
    pub binary: BinaryFootprint,
    pub qt_bundle_reference: QtBundleReference,
    pub binary_vs_qt_bundle: Option<f64>,
    pub source: SourceFootprint,
}

fn ldd_libraries(binary: &Path) -> (bool, Vec<String>) {
    let output = match Command::new("ldd").arg(binary).output() {
        Ok(output) => output,
        Err(_) => return (false, Vec::new()),
    };
    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut libraries = Vec::new();
    if output.status.success() || !stdout.trim().is_empty() {
        for line in stdout.lines() {
            let line = line.trim();
            if line.is_empty() || line.contains("not a dynamic executable") {
                continue;
            }
            let name = if let Some((left, _)) = line.split_once("=>") {
                left.trim().to_string()
            } else if let Some((left, _)) = line.split_once(" (0x") {
                let left = left.trim();
                Path::new(left)
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| left.to_string())
            } else {
                line.split_whitespace().next().unwrap_or("").to_string()
            };
            if !name.is_empty() {
                libraries.push(name);
            }
        }
        (true, libraries)
    } else {
        (false, Vec::new())
    }
}

fn is_qt_library(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.starts_with("libqt")
        || lower.contains("libqt6")
        || lower.contains("libqrhi")
        || lower.contains("libquickshell")
}

fn binary_footprint(path: Option<&Path>) -> BinaryFootprint {
    let Some(path) = path else {
        return BinaryFootprint {
            path: String::new(),
            present: false,
            size_bytes: 0,
            ldd_available: false,
            ldd_dependency_count: 0,
            ldd_libraries: Vec::new(),
            has_qt: false,
            qt_libraries: Vec::new(),
        };
    };
    let present = path.is_file();
    if !present {
        return BinaryFootprint {
            path: path.display().to_string(),
            present: false,
            size_bytes: 0,
            ldd_available: false,
            ldd_dependency_count: 0,
            ldd_libraries: Vec::new(),
            has_qt: false,
            qt_libraries: Vec::new(),
        };
    }
    let size_bytes = fs::metadata(path).map(|m| m.len()).unwrap_or(0);
    let (ldd_available, libraries) = ldd_libraries(path);
    let qt_libraries: Vec<String> = libraries
        .iter()
        .filter(|name| is_qt_library(name))
        .cloned()
        .collect();
    BinaryFootprint {
        path: path.display().to_string(),
        present: true,
        size_bytes,
        ldd_available,
        ldd_dependency_count: libraries.len(),
        ldd_libraries: libraries,
        has_qt: !qt_libraries.is_empty(),
        qt_libraries,
    }
}

fn qt_bundle_reference(explicit: Option<&Path>, workspace: &Path) -> QtBundleReference {
    let path = explicit
        .map(Path::to_path_buf)
        .unwrap_or_else(|| workspace.join("dist/kani-0.1.29-x86_64.tar.gz"));
    if path.is_file() {
        let bytes = fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
        QtBundleReference {
            bytes,
            source: "local_archive".to_string(),
            path: Some(path.display().to_string()),
        }
    } else {
        QtBundleReference {
            bytes: DOCUMENTED_QT_BUNDLE_BYTES,
            source: "documented_reference".to_string(),
            path: None,
        }
    }
}

struct SourceCounts {
    files: usize,
    lines: usize,
}

fn count_lines(path: &Path) -> usize {
    fs::read_to_string(path)
        .map(|text| text.lines().count())
        .unwrap_or(0)
}

fn walk_sources(
    root: &Path,
    dir: &Path,
    rust: &mut SourceCounts,
    qml: &mut SourceCounts,
    wgsl: &mut SourceCounts,
) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if path.is_dir() {
            if matches!(
                name.as_str(),
                "target" | "dist" | ".git" | "node_modules" | "tmp" | "legacy"
            ) {
                continue;
            }
            // Only workspace crate sources participate in the crate footprint.
            walk_sources(root, &path, rust, qml, wgsl);
        } else {
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
            let target = match ext {
                "rs" => Some(&mut *rust),
                "qml" => Some(&mut *qml),
                "wgsl" => Some(&mut *wgsl),
                _ => None,
            };
            if let Some(counts) = target {
                counts.files += 1;
                counts.lines += count_lines(&path);
            }
        }
    }
    let _ = root;
}

fn source_footprint(workspace: &Path) -> SourceFootprint {
    let crates_dir = workspace.join("crates");
    let mut crates = 0usize;
    if let Ok(entries) = fs::read_dir(&crates_dir) {
        for entry in entries.flatten() {
            if entry.path().is_dir() && entry.path().join("Cargo.toml").is_file() {
                crates += 1;
            }
        }
    }
    let mut rust = SourceCounts { files: 0, lines: 0 };
    let mut qml = SourceCounts { files: 0, lines: 0 };
    let mut wgsl = SourceCounts { files: 0, lines: 0 };
    walk_sources(workspace, &crates_dir, &mut rust, &mut qml, &mut wgsl);
    let total_source_files = rust.files + qml.files + wgsl.files;
    let total_source_lines = rust.lines + qml.lines + wgsl.lines;
    SourceFootprint {
        workspace_root: workspace.display().to_string(),
        crates,
        rust_files: rust.files,
        rust_lines: rust.lines,
        qml_files: qml.files,
        qml_lines: qml.lines,
        wgsl_files: wgsl.files,
        wgsl_lines: wgsl.lines,
        total_source_files,
        total_source_lines,
    }
}

fn default_binary(workspace: &Path) -> Option<PathBuf> {
    if let Some(explicit) = std::env::var_os("KANI_BIN") {
        if !explicit.is_empty() {
            return Some(PathBuf::from(explicit));
        }
    }
    if let Ok(current) = std::env::current_exe() {
        if let Some(dir) = current.parent() {
            let sibling = dir.join("Kani");
            if sibling.is_file() {
                return Some(sibling);
            }
        }
    }
    for candidate in [
        workspace.join("target/release/Kani"),
        workspace.join("target/debug/Kani"),
    ] {
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

/// Measure binary size/dependencies, old Qt bundle reference and source size.
pub fn run_footprint(
    workspace: &Path,
    binary: Option<&Path>,
    qt_bundle: Option<&Path>,
) -> Result<FootprintSection, String> {
    let resolved_binary = binary
        .map(Path::to_path_buf)
        .or_else(|| default_binary(workspace));
    let binary = binary_footprint(resolved_binary.as_deref());
    let qt_bundle_reference = qt_bundle_reference(qt_bundle, workspace);
    let binary_vs_qt_bundle = if qt_bundle_reference.bytes > 0 && binary.present {
        Some(binary.size_bytes as f64 / qt_bundle_reference.bytes as f64)
    } else {
        None
    };
    let source = source_footprint(workspace);
    Ok(FootprintSection {
        binary,
        qt_bundle_reference,
        binary_vs_qt_bundle,
        source,
    })
}
