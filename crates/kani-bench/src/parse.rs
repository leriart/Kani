// SPDX-License-Identifier: AGPL-3.0-only
//! Corpus parsing throughput benchmark (QML read + parse).

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use serde::{Deserialize, Serialize};

use crate::env::median;

/// Directory names that never belong to a QML source corpus.
pub const DEFAULT_SKIPPED_DIRS: &[&str] = &["target", "dist", ".git", "node_modules", "tmp"];

/// Extra directories excluded from the installed Kabuto Shell corpus.
pub const KABUTO_SKIPPED_DIRS: &[&str] = &["tests", "docs", "docs-test"];

/// One parsed corpus entry.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CorpusParseReport {
    pub label: String,
    pub root: String,
    pub present: bool,
    pub skipped_reason: Option<String>,
    pub files: usize,
    pub bytes: u64,
    pub failures: usize,
    pub failure_samples: Vec<String>,
    pub runs_ms: Vec<f64>,
    pub elapsed_ms_median: f64,
    pub files_per_s: f64,
    pub mb_per_s: f64,
}

/// Aggregate parsing throughput for all configured corpora.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParseSection {
    pub corpora: Vec<CorpusParseReport>,
    pub total_files: usize,
    pub total_bytes: u64,
    pub elapsed_ms_median: f64,
    pub files_per_s: f64,
    pub mb_per_s: f64,
    pub total_failures: usize,
}

#[derive(Debug, Clone)]
struct CorpusFile {
    absolute: PathBuf,
    relative: String,
}

fn collect_qml_files(
    root: &Path,
    extra_skipped: &[&str],
) -> std::io::Result<Vec<CorpusFile>> {
    let mut out = Vec::new();
    collect_into(root, root, extra_skipped, &mut out)?;
    out.sort_by(|a, b| a.relative.cmp(&b.relative));
    Ok(out)
}

fn collect_into(
    root: &Path,
    dir: &Path,
    extra_skipped: &[&str],
    out: &mut Vec<CorpusFile>,
) -> std::io::Result<()> {
    let mut paths: Vec<PathBuf> = fs::read_dir(dir)?
        .flatten()
        .map(|entry| entry.path())
        .collect();
    paths.sort();
    for path in paths {
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        if path.is_dir() {
            if DEFAULT_SKIPPED_DIRS.contains(&name.as_str())
                || extra_skipped.contains(&name.as_str())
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

fn parse_once(files: &[CorpusFile]) -> Vec<String> {
    let mut failures = Vec::new();
    for file in files {
        match fs::read_to_string(&file.absolute) {
            Ok(source) => {
                if let Err(error) = qml_syntax::parse_str(&source) {
                    failures.push(format!("{}: {error}", file.relative));
                }
            }
            Err(error) => failures.push(format!("{}: {error}", file.relative)),
        }
    }
    failures
}

fn measure_corpus(
    label: &str,
    root: &Path,
    extra_skipped: &[&str],
    present: bool,
    skipped_reason: Option<String>,
    runs: usize,
) -> Result<CorpusParseReport, String> {
    if !present {
        return Ok(CorpusParseReport {
            label: label.to_string(),
            root: root.display().to_string(),
            present: false,
            skipped_reason,
            files: 0,
            bytes: 0,
            failures: 0,
            failure_samples: Vec::new(),
            runs_ms: Vec::new(),
            elapsed_ms_median: 0.0,
            files_per_s: 0.0,
            mb_per_s: 0.0,
        });
    }
    let files = collect_qml_files(root, extra_skipped)
        .map_err(|e| format!("walk {}: {e}", root.display()))?;
    let mut total_bytes = 0u64;
    for file in &files {
        total_bytes = total_bytes.saturating_add(
            fs::metadata(&file.absolute)
                .map(|m| m.len())
                .unwrap_or(0),
        );
    }
    let runs = runs.max(1);
    let mut runs_ms = Vec::with_capacity(runs);
    let mut failure_samples = Vec::new();
    let mut failures = 0usize;
    for _ in 0..runs {
        let started = Instant::now();
        let current = parse_once(&files);
        let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
        runs_ms.push(elapsed_ms);
        failures = current.len();
        failure_samples = current.into_iter().take(10).collect();
    }
    let elapsed_ms_median = median(&runs_ms);
    let seconds = (elapsed_ms_median / 1000.0).max(f64::MIN_POSITIVE);
    Ok(CorpusParseReport {
        label: label.to_string(),
        root: root.display().to_string(),
        present: true,
        skipped_reason: None,
        files: files.len(),
        bytes: total_bytes,
        failures,
        failure_samples,
        runs_ms,
        elapsed_ms_median,
        files_per_s: files.len() as f64 / seconds,
        mb_per_s: total_bytes as f64 / (1024.0 * 1024.0) / seconds,
    })
}

/// Benchmark parsing of the Kani workspace corpus and (when available) Kabuto Shell.
pub fn run_parse(
    kani_root: &Path,
    kabuto_root: Option<&Path>,
    runs: usize,
) -> Result<ParseSection, String> {
    let mut corpora = Vec::new();
    if kani_root.is_dir() {
        corpora.push(measure_corpus("kani", kani_root, &[], true, None, runs)?);
    } else {
        corpora.push(measure_corpus(
            "kani",
            kani_root,
            &[],
            false,
            Some(format!("not a directory: {}", kani_root.display())),
            runs,
        )?);
    }
    match kabuto_root {
        Some(root) if root.is_dir() => {
            corpora.push(measure_corpus(
                "kabuto-shell",
                root,
                KABUTO_SKIPPED_DIRS,
                true,
                None,
                runs,
            )?);
        }
        Some(root) => {
            corpora.push(measure_corpus(
                "kabuto-shell",
                root,
                KABUTO_SKIPPED_DIRS,
                false,
                Some(format!("not a directory: {}", root.display())),
                runs,
            )?);
        }
        None => {
            corpora.push(measure_corpus(
                "kabuto-shell",
                Path::new("<kabuto-shell>"),
                KABUTO_SKIPPED_DIRS,
                false,
                Some("kabuto-shell checkout not found".to_string()),
                runs,
            )?);
        }
    }

    let total_files = corpora.iter().map(|c| c.files).sum();
    let total_bytes = corpora.iter().map(|c| c.bytes).sum();
    let elapsed_ms_median: f64 = corpora.iter().map(|c| c.elapsed_ms_median).sum();
    let total_failures = corpora.iter().map(|c| c.failures).sum();
    let seconds = (elapsed_ms_median / 1000.0).max(f64::MIN_POSITIVE);
    Ok(ParseSection {
        corpora,
        total_files,
        total_bytes,
        elapsed_ms_median,
        files_per_s: total_files as f64 / seconds,
        mb_per_s: total_bytes as f64 / (1024.0 * 1024.0) / seconds,
        total_failures,
    })
}
