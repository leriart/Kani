// SPDX-License-Identifier: AGPL-3.0-only
//! QML startup and persistent disk cache benchmark (cold vs warm).

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

use qml_runtime::{Engine, EngineConfig, QmlCacheConfig, QmlCacheStats, Severity};
use serde::{Deserialize, Serialize};

use crate::env::{median, read_self_rss, TempDir};

/// Serializable cache counters captured after a load.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CacheStatsReport {
    pub hits: u64,
    pub misses: u64,
    pub writes: u64,
    pub evicted: u64,
    pub corruptions: u64,
    pub cleanup_removed: u64,
    pub bytes_read: u64,
    pub bytes_written: u64,
    pub parses: u64,
    pub write_errors: u64,
}

impl From<QmlCacheStats> for CacheStatsReport {
    fn from(stats: QmlCacheStats) -> Self {
        Self {
            hits: stats.hits,
            misses: stats.misses,
            writes: stats.writes,
            evicted: stats.evicted,
            corruptions: stats.corruptions,
            cleanup_removed: stats.cleanup_removed,
            bytes_read: stats.bytes_read,
            bytes_written: stats.bytes_written,
            parses: stats.parses,
            write_errors: stats.write_errors,
        }
    }
}

/// Cold or warm aggregate for one fixture.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StartupVariant {
    pub runs: usize,
    pub runs_ms: Vec<f64>,
    pub ms_median: f64,
    pub cache: CacheStatsReport,
    pub objects: usize,
    pub bindings: usize,
    pub timers: usize,
    pub scopes: usize,
    pub diagnostics: usize,
    pub errors: usize,
    pub rss_bytes: u64,
    pub peak_rss_bytes: u64,
}

/// One loaded QML fixture (real Kabuto file or deterministic synthetic fallback).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StartupFixture {
    pub label: String,
    pub path: String,
    pub engine: String,
    pub present: bool,
    pub loaded: bool,
    pub skipped_reason: Option<String>,
    pub cold: Option<StartupVariant>,
    pub warm: Option<StartupVariant>,
    pub equal_object_counts: Option<bool>,
}

/// Startup/cache benchmark section.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StartupSection {
    pub fixtures: Vec<StartupFixture>,
}

#[derive(Debug, Clone, Copy)]
enum EngineKind {
    QmlRuntime,
    KaniRuntime,
}

impl EngineKind {
    fn label(self) -> &'static str {
        match self {
            Self::QmlRuntime => "qml-runtime",
            Self::KaniRuntime => "kani-runtime",
        }
    }
}

struct LoadOutcome {
    ms: f64,
    cache: CacheStatsReport,
    objects: usize,
    bindings: usize,
    timers: usize,
    scopes: usize,
    diagnostics: usize,
    errors: usize,
    rss_bytes: u64,
    peak_rss_bytes: u64,
}

fn collect_stats(engine: &Engine) -> (usize, usize, usize, usize, usize, usize) {
    let diagnostics = engine.diagnostics();
    let errors = diagnostics
        .iter()
        .filter(|d| d.severity == Severity::Error)
        .count();
    let objects = engine.object_ids().len();
    let bindings = engine.bindings().len();
    let timers = engine
        .object_ids()
        .into_iter()
        .filter(|id| engine.type_name(*id) == Some("Timer"))
        .count();
    (
        objects,
        bindings,
        timers,
        engine.scope_count(),
        diagnostics.len(),
        errors,
    )
}

fn load_plain(path: &Path, cache_dir: &Path) -> Result<LoadOutcome, String> {
    let started = Instant::now();
    let config = EngineConfig {
        strict: false,
        qml_cache: QmlCacheConfig::at(cache_dir),
        ..EngineConfig::default()
    };
    let mut engine = Engine::with_config(config);
    engine
        .load_file(path)
        .map_err(|e| format!("load {}: {e}", path.display()))?;
    let ms = started.elapsed().as_secs_f64() * 1000.0;
    let cache = engine
        .qml_cache_stats()
        .map(CacheStatsReport::from)
        .unwrap_or_default();
    let (objects, bindings, timers, scopes, diagnostics, errors) = collect_stats(&engine);
    let (rss_bytes, peak_rss_bytes) = read_self_rss();
    Ok(LoadOutcome {
        ms,
        cache,
        objects,
        bindings,
        timers,
        scopes,
        diagnostics,
        errors,
        rss_bytes,
        peak_rss_bytes,
    })
}

fn load_runtime(path: &Path, cache_dir: &Path) -> Result<LoadOutcome, String> {
    let started = Instant::now();
    let config = EngineConfig {
        strict: false,
        qml_cache: QmlCacheConfig::at(cache_dir),
        ..EngineConfig::default()
    };
    let engine = Engine::with_config(config);
    let runtime_config = kani_runtime::RuntimeConfig::isolated().with_screens(vec![
        kani_runtime::Screen::new("KANI-1", 1920, 1080, 1.0, true),
    ]);
    let mut runtime = kani_runtime::Runtime::from_engine(engine, runtime_config);
    runtime
        .load_file(path)
        .map_err(|e| format!("runtime load {}: {e}", path.display()))?;
    let ms = started.elapsed().as_secs_f64() * 1000.0;
    let engine = runtime.engine();
    let cache = engine
        .qml_cache_stats()
        .map(CacheStatsReport::from)
        .unwrap_or_default();
    let (objects, bindings, timers, scopes, diagnostics, errors) = collect_stats(engine);
    let (rss_bytes, peak_rss_bytes) = read_self_rss();
    Ok(LoadOutcome {
        ms,
        cache,
        objects,
        bindings,
        timers,
        scopes,
        diagnostics,
        errors,
        rss_bytes,
        peak_rss_bytes,
    })
}

fn load_once(kind: EngineKind, path: &Path, cache_dir: &Path) -> Result<LoadOutcome, String> {
    match kind {
        EngineKind::QmlRuntime => load_plain(path, cache_dir),
        EngineKind::KaniRuntime => load_runtime(path, cache_dir),
    }
}

fn variant_from_outcomes(outcomes: &[LoadOutcome]) -> StartupVariant {
    let last = outcomes.last().expect("at least one run");
    let runs_ms: Vec<f64> = outcomes.iter().map(|o| o.ms).collect();
    StartupVariant {
        runs: outcomes.len(),
        runs_ms: runs_ms.clone(),
        ms_median: median(&runs_ms),
        cache: last.cache.clone(),
        objects: last.objects,
        bindings: last.bindings,
        timers: last.timers,
        scopes: last.scopes,
        diagnostics: last.diagnostics,
        errors: last.errors,
        rss_bytes: last.rss_bytes,
        peak_rss_bytes: last.peak_rss_bytes,
    }
}

fn measure_fixture(
    label: &str,
    path: &Path,
    kind: EngineKind,
    cache_root: &Path,
    runs: usize,
) -> StartupFixture {
    let base = StartupFixture {
        label: label.to_string(),
        path: path.display().to_string(),
        engine: kind.label().to_string(),
        present: path.is_file(),
        loaded: false,
        skipped_reason: None,
        cold: None,
        warm: None,
        equal_object_counts: None,
    };
    if !path.is_file() {
        return StartupFixture {
            skipped_reason: Some(format!("fixture not found: {}", path.display())),
            ..base
        };
    }

    let runs = runs.max(1);
    let mut cold_outcomes = Vec::with_capacity(runs);
    for index in 0..runs {
        let cache_dir = cache_root.join(format!("cold-{index}"));
        match load_once(kind, path, &cache_dir) {
            Ok(outcome) => cold_outcomes.push(outcome),
            Err(error) => {
                return StartupFixture {
                    skipped_reason: Some(error),
                    ..base
                };
            }
        }
    }

    // Populate the warm cache once with a throwaway load, then time fresh
    // engines that should hit the populated cache.
    let warm_cache = cache_root.join("warm");
    if let Err(error) = load_once(kind, path, &warm_cache) {
        return StartupFixture {
            skipped_reason: Some(error),
            ..base
        };
    }
    let mut warm_outcomes = Vec::with_capacity(runs);
    for _ in 0..runs {
        match load_once(kind, path, &warm_cache) {
            Ok(outcome) => warm_outcomes.push(outcome),
            Err(error) => {
                return StartupFixture {
                    skipped_reason: Some(error),
                    ..base
                };
            }
        }
    }

    let cold = variant_from_outcomes(&cold_outcomes);
    let warm = variant_from_outcomes(&warm_outcomes);
    let equal_object_counts = Some(cold.objects == warm.objects);
    StartupFixture {
        loaded: true,
        cold: Some(cold),
        warm: Some(warm),
        equal_object_counts,
        ..base
    }
}

fn synthetic_qml(nodes: usize) -> String {
    let mut source = String::from("import QtQuick\nItem {\n    width: 1280\n    height: 720\n");
    for index in 0..nodes {
        let column = index % 20;
        let row = index / 20;
        source.push_str(&format!(
            "    Rectangle {{\n        x: {}\n        y: {}\n        width: 48\n        height: 48\n        radius: 6\n        color: \"#{:02x}{:02x}{:02x}\"\n        property int index: {}\n    }}\n",
            column * 56,
            row * 56,
            40 + (index % 7) * 25,
            80 + (index % 5) * 30,
            140 + (index % 3) * 40,
            index
        ));
    }
    source.push_str("}\n");
    source
}

/// Benchmark cold vs warm QML startup with the persistent disk cache enabled in
/// a temporary directory. Includes Kabuto fixtures when present and a generated
/// large synthetic fixture as a stable fallback.
pub fn run_startup(
    kabuto_root: Option<&Path>,
    runs: usize,
    include_shell: bool,
    quick: bool,
) -> Result<StartupSection, String> {
    let tmp = TempDir::new("startup")?;
    let source_dir = tmp.child("synthetic");
    fs::create_dir_all(&source_dir)
        .map_err(|e| format!("create synthetic dir {}: {e}", source_dir.display()))?;
    let synthetic_path = source_dir.join("Main.qml");
    let synthetic_nodes = if quick { 120 } else { 300 };
    fs::write(&synthetic_path, synthetic_qml(synthetic_nodes))
        .map_err(|e| format!("write synthetic QML: {e}"))?;

    let cache_root = tmp.child("cache");
    fs::create_dir_all(&cache_root)
        .map_err(|e| format!("create cache root: {e}"))?;

    let mut fixtures = Vec::new();

    if let Some(root) = kabuto_root {
        let spectrum = root.join("theme/SpectrumFeed.qml");
        fixtures.push(measure_fixture(
            "kabuto-spectrum",
            &spectrum,
            EngineKind::KaniRuntime,
            &cache_root.join("spectrum"),
            runs,
        ));
        if include_shell {
            // Measuring the full shell once keeps the benchmark bounded while
            // still capturing cold vs warm real-tree behavior.
            fixtures.push(measure_fixture(
                "kabuto-shell",
                &root.join("shell.qml"),
                EngineKind::KaniRuntime,
                &cache_root.join("shell"),
                1,
            ));
        }
    } else {
        fixtures.push(StartupFixture {
            label: "kabuto-spectrum".to_string(),
            path: "<kabuto-shell>/theme/SpectrumFeed.qml".to_string(),
            engine: "kani-runtime".to_string(),
            present: false,
            loaded: false,
            skipped_reason: Some("kabuto-shell checkout not found".to_string()),
            cold: None,
            warm: None,
            equal_object_counts: None,
        });
    }

    fixtures.push(measure_fixture(
        "synthetic-large",
        &synthetic_path,
        EngineKind::QmlRuntime,
        &cache_root.join("synthetic"),
        runs,
    ));

    Ok(StartupSection { fixtures })
}

/// Path helper used by tests and callers that need a synthetic fixture path.
pub fn write_synthetic_fixture(dir: &Path, nodes: usize) -> Result<PathBuf, String> {
    fs::create_dir_all(dir).map_err(|e| format!("create {}: {e}", dir.display()))?;
    let path = dir.join("SyntheticBench.qml");
    fs::write(&path, synthetic_qml(nodes)).map_err(|e| format!("write fixture: {e}"))?;
    Ok(path)
}
