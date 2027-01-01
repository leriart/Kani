// SPDX-License-Identifier: AGPL-3.0-only
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;

use kani_bench::{
    BenchCommand, BenchConfig, DOCUMENTED_QT_BUNDLE_BYTES, run_async, run_footprint, run_memory,
    run_parse, run_render, run_report, run_startup,
};

static NEXT_ID: AtomicU64 = AtomicU64::new(0);
static GPU_LOCK: Mutex<()> = Mutex::new(());

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let base = std::env::temp_dir();
        let dir = base.join(format!(
            "kani-bench-test-{}-{}-{}",
            std::process::id(),
            tag,
            NEXT_ID.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn parse_counts_files_bytes_and_failures() {
    let tmp = TempDir::new("parse");
    let root = tmp.path().join("corpus");
    fs::create_dir_all(root.join("sub")).unwrap();
    fs::create_dir_all(root.join("target")).unwrap();
    fs::write(
        root.join("A.qml"),
        "import QtQuick\nItem { width: 10; height: 10 }\n",
    )
    .unwrap();
    fs::write(
        root.join("sub/B.qml"),
        "import QtQuick\nRectangle { color: \"#123456\" }\n",
    )
    .unwrap();
    // Generated directories are skipped even when they contain broken QML.
    fs::write(root.join("target/Broken.qml"), "QtObject {").unwrap();

    let section = run_parse(&root, None, 2).unwrap();
    assert_eq!(section.corpora.len(), 2);
    let kani = &section.corpora[0];
    assert_eq!(kani.label, "kani");
    assert!(kani.present);
    assert_eq!(kani.files, 2);
    assert!(kani.bytes > 0);
    assert_eq!(kani.failures, 0);
    assert_eq!(kani.runs_ms.len(), 2);
    assert!(kani.elapsed_ms_median.is_finite());
    assert!(kani.elapsed_ms_median >= 0.0);
    assert!(kani.files_per_s.is_finite());
    assert!(kani.mb_per_s.is_finite());

    let kabuto = &section.corpora[1];
    assert_eq!(kabuto.label, "kabuto-shell");
    assert!(!kabuto.present);
    assert_eq!(kabuto.files, 0);
    assert_eq!(section.total_files, 2);
    assert_eq!(section.total_failures, 0);
    assert!(section.total_bytes >= kani.bytes);
    assert!(section.elapsed_ms_median.is_finite());
}

#[test]
fn startup_cold_misses_and_warm_hits_cache() {
    let section = run_startup(None, 1, false, true).unwrap();
    let synthetic = section
        .fixtures
        .iter()
        .find(|fixture| fixture.label == "synthetic-large")
        .expect("synthetic fixture present");
    assert!(synthetic.present);
    assert!(synthetic.loaded);
    assert_eq!(synthetic.equal_object_counts, Some(true));
    let cold = synthetic.cold.as_ref().expect("cold results");
    let warm = synthetic.warm.as_ref().expect("warm results");
    assert_eq!(cold.runs, 1);
    assert_eq!(warm.runs, 1);
    assert!(cold.cache.misses >= 1);
    assert!(cold.cache.parses >= 1);
    assert!(cold.cache.writes >= 1);
    assert!(cold.cache.bytes_written > 0);
    assert!(warm.cache.hits >= 1);
    assert_eq!(warm.cache.misses, 0);
    assert_eq!(warm.cache.parses, 0);
    assert!(warm.cache.bytes_read > 0);
    assert_eq!(warm.cache.writes, 0);
    assert!(cold.objects > 0);
    assert_eq!(cold.objects, warm.objects);
    assert_eq!(cold.bindings, warm.bindings);
    assert_eq!(cold.errors, 0);
    assert_eq!(warm.errors, 0);
    assert!(cold.ms_median.is_finite() && cold.ms_median >= 0.0);
    assert!(warm.ms_median.is_finite() && warm.ms_median >= 0.0);
    assert!(cold.peak_rss_bytes > 0 || !cfg!(target_os = "linux"));

    let skipped = section
        .fixtures
        .iter()
        .find(|fixture| fixture.label == "kabuto-spectrum")
        .expect("kabuto fixture entry");
    assert!(!skipped.present);
    assert!(!skipped.loaded);
    assert!(skipped.skipped_reason.is_some());
}

#[test]
fn async_loader_ticks_scale_with_budget_and_sync_blocks() {
    let section = run_async(12, &[1, 4], 1).unwrap();
    assert_eq!(section.workload_children, 12);
    assert_eq!(section.cases.len(), 3);
    let async1 = &section.cases[0];
    let async4 = &section.cases[1];
    let sync = &section.cases[2];
    assert_eq!(async1.kind, "async");
    assert_eq!(async4.kind, "async");
    assert_eq!(sync.kind, "sync");
    assert!(async1.final_ready);
    assert!(async4.final_ready);
    assert!(sync.final_ready);
    assert_eq!(sync.ticks, 0);
    assert_eq!(sync.budget, 0);
    assert_eq!(sync.pauses, 0);
    assert!(async1.ticks > async4.ticks);
    assert!(async4.ticks > 0);
    assert_eq!(async1.per_tick_objects.len(), async1.ticks);
    assert_eq!(async4.per_tick_objects.len(), async4.ticks);
    assert_eq!(async1.pauses, 0);
    assert_eq!(async4.pauses, 0);
    assert!(async1.max_objects_per_tick <= 1);
    assert!(async4.max_objects_per_tick <= 4);
    assert_eq!(async1.loader_objects, 13);
    assert_eq!(async4.loader_objects, 13);
    assert_eq!(sync.loader_objects, 13);
    assert_eq!(async1.total_objects, sync.total_objects);
    assert_eq!(async4.total_objects, sync.total_objects);
    assert!(async1.elapsed_ms_median.is_finite());
    assert!(sync.elapsed_ms_median.is_finite());

    let pause = &section.pause_resume;
    assert_eq!(pause.paused_ticks, 4);
    assert_eq!(pause.objects_while_paused, 0);
    assert_eq!(pause.progress_while_paused, 0.0);
    assert!(pause.resumed_ticks > 0);
    assert!(pause.final_ready);
    assert!(pause.paused_ms_median.is_finite());
    assert!(pause.resumed_ms_median.is_finite());
}

#[test]
fn renderer_reports_valid_metrics_or_skips_cleanly() {
    let _guard = GPU_LOCK.lock().unwrap();
    let section = run_render(128, 72, 2, 1).unwrap();
    if !section.available {
        eprintln!(
            "skipping renderer assertions: {}",
            section.skip_reason.as_deref().unwrap_or("no adapter")
        );
        return;
    }
    let adapter = section.adapter.as_ref().expect("adapter info");
    assert!(!adapter.name.is_empty());
    assert!(!adapter.backend.is_empty());
    assert!(section.scene_nodes > 0);
    assert_eq!(section.frames_per_run, 2);
    assert_eq!(section.runs, 1);
    assert_eq!(section.runs_ms_per_frame.len(), 1);
    assert!(section.first_frame_ms.is_finite() && section.first_frame_ms >= 0.0);
    assert!(section.ms_per_frame_median.is_finite() && section.ms_per_frame_median >= 0.0);
    assert!(section.fps.is_finite() && section.fps >= 0.0);
    assert!(section.draw_calls > 0);
    assert!(section.textures >= 2);
    assert!(section.texture_bytes > 0);
    assert!(section.vram_estimate_bytes >= section.texture_bytes);
    assert!(section.rss_bytes > 0 || !cfg!(target_os = "linux"));
    assert!(section.caches.cached_bytes > 0);
}

#[test]
fn memory_bounds_and_reclaim_hold_or_skip_cleanly() {
    let _guard = GPU_LOCK.lock().unwrap();
    let section = run_memory(128, 72, true).unwrap();
    if !section.available {
        eprintln!(
            "skipping memory assertions: {}",
            section.skip_reason.as_deref().unwrap_or("no adapter")
        );
        return;
    }
    let stress = section.stress.as_ref().expect("stress report");
    assert!(stress.nodes > 0);
    assert!(stress.before_reclaim.caches.cached_bytes > 0);
    assert!(stress.reclaim_freed_bytes > 0);
    assert!(
        stress.after_reclaim.caches.cached_bytes < stress.before_reclaim.caches.cached_bytes
    );
    assert_eq!(stress.after_reclaim.caches.image_texture_count, 0);
    assert_eq!(stress.after_reclaim.caches.layer_pool_bytes, 0);
    assert_eq!(stress.after_reclaim.caches.layer_pool_len, 0);

    let bounds = section.bounds.as_ref().expect("bounds report");
    assert!(
        bounds.within_limits,
        "bounds exceeded: glyph={} atlas={} image={} texture={} layers={} stats={:?}",
        bounds.glyph_cache_within,
        bounds.glyph_atlas_within,
        bounds.image_cache_within,
        bounds.texture_cache_within,
        bounds.layer_pool_within,
        bounds.before_reclaim.stats
    );
    assert!(bounds.before_reclaim.stats.glyph_cache_bytes <= bounds.limits.glyph_cache_max_bytes as u64);
    assert!(bounds.before_reclaim.stats.glyph_atlas_bytes <= bounds.limits.atlas_max_bytes as u64);
    assert!(bounds.before_reclaim.stats.image_cache_bytes <= bounds.limits.image_max_bytes);
    assert!(bounds.before_reclaim.stats.texture_cache_bytes <= bounds.limits.image_max_texture_bytes);
    assert!(bounds.before_reclaim.stats.layer_pool_bytes <= bounds.limits.layer_pool_max_bytes);
    assert!(bounds.after_reclaim.caches.cached_bytes <= bounds.before_reclaim.caches.cached_bytes);
    let soak = section.soak.as_ref().expect("soak report");
    assert!(soak.within_bounds, "soak bounds exceeded: {soak:?}");
    assert!(soak.stable_counts, "steady-state counts grew: {soak:?}");
    assert!(soak.video_within);
    assert!(soak.video_frames_uploaded > 0);
    assert!(soak.max_textures >= soak.baseline_textures);
}

#[test]
fn footprint_counts_sources_binary_and_qt_reference() {
    let tmp = TempDir::new("footprint");
    let workspace = tmp.path().join("ws");
    fs::create_dir_all(workspace.join("crates/a/src")).unwrap();
    fs::create_dir_all(workspace.join("crates/b/src")).unwrap();
    fs::create_dir_all(workspace.join("target")).unwrap();
    fs::write(workspace.join("crates/a/Cargo.toml"), "[package]\nname=\"a\"\n").unwrap();
    fs::write(workspace.join("crates/b/Cargo.toml"), "[package]\nname=\"b\"\n").unwrap();
    fs::write(workspace.join("crates/a/src/lib.rs"), "fn a() {}\n// line\n").unwrap();
    fs::write(workspace.join("crates/b/src/main.rs"), "fn main() {}\n").unwrap();
    fs::write(workspace.join("crates/b/Main.qml"), "import QtQuick\nItem {}\n").unwrap();
    fs::write(workspace.join("crates/b/shader.wgsl"), "// a\n// b\n").unwrap();
    fs::write(workspace.join("target/ignored.rs"), "ignored\nignored\n").unwrap();

    let bin = tmp.path().join("fake-bin");
    fs::write(&bin, b"not an elf").unwrap();
    let missing_bundle = tmp.path().join("missing.tar.gz");

    let section = run_footprint(&workspace, Some(&bin), Some(&missing_bundle)).unwrap();
    assert!(section.binary.present);
    assert_eq!(section.binary.size_bytes, 10);
    assert_eq!(section.binary.path, bin.display().to_string());
    assert!(!section.binary.has_qt);
    assert!(section.binary.qt_libraries.is_empty());
    assert_eq!(section.qt_bundle_reference.source, "documented_reference");
    assert_eq!(section.qt_bundle_reference.bytes, DOCUMENTED_QT_BUNDLE_BYTES);
    assert_eq!(section.qt_bundle_reference.path, None);
    assert!(section.binary_vs_qt_bundle.is_some());

    assert_eq!(section.source.crates, 2);
    assert_eq!(section.source.rust_files, 2);
    assert_eq!(section.source.rust_lines, 3);
    assert_eq!(section.source.qml_files, 1);
    assert_eq!(section.source.qml_lines, 2);
    assert_eq!(section.source.wgsl_files, 1);
    assert_eq!(section.source.wgsl_lines, 2);
    assert_eq!(section.source.total_source_files, 4);
    assert_eq!(section.source.total_source_lines, 7);

    let local_bundle = tmp.path().join("qt-bundle.tar.gz");
    fs::write(&local_bundle, vec![0u8; 1024]).unwrap();
    let local = run_footprint(&workspace, Some(&bin), Some(&local_bundle)).unwrap();
    assert_eq!(local.qt_bundle_reference.source, "local_archive");
    assert_eq!(local.qt_bundle_reference.bytes, 1024);
    assert_eq!(
        local.qt_bundle_reference.path.as_deref(),
        Some(local_bundle.to_string_lossy().as_ref())
    );
}

#[test]
fn report_json_schema_has_stable_top_level_keys() {
    let tmp = TempDir::new("report");
    let root = tmp.path().join("corpus");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("Main.qml"), "import QtQuick\nItem {}\n").unwrap();
    let mut config = BenchConfig::test_quick(&root, None);
    config.runs = 1;
    let report = run_report(&config, BenchCommand::Parse).unwrap();
    let value: serde_json::Value = serde_json::from_str(&report.to_json()).unwrap();
    let object = value.as_object().unwrap();
    let expected = [
        "schema_version",
        "tool",
        "tool_version",
        "mode",
        "runs",
        "frames",
        "environment",
        "parse",
        "startup",
        "async_loader",
        "render",
        "memory",
        "footprint",
    ];
    let keys: Vec<&str> = object.keys().map(String::as_str).collect();
    assert_eq!(keys.len(), expected.len());
    for key in expected {
        assert!(object.contains_key(key), "missing key {key}");
    }
    assert_eq!(value["schema_version"], 1);
    assert_eq!(value["tool"], "kani-bench");
    assert_eq!(value["mode"], "quick");
    assert!(value["parse"].is_object());
    assert!(value["startup"].is_null());
    assert!(value["async_loader"].is_null());
    assert!(value["render"].is_null());
    assert!(value["memory"].is_null());
    assert!(value["footprint"].is_null());
    assert!(value["environment"]["rustc"].as_str().is_some_and(|s| !s.is_empty()));
    let roundtrip = kani_bench::BenchReport::from_json(&report.to_json()).unwrap();
    assert_eq!(roundtrip.schema_version, report.schema_version);
    assert_eq!(roundtrip.tool, report.tool);
    assert_eq!(roundtrip.mode, report.mode);
    assert_eq!(
        roundtrip.parse.as_ref().map(|p| p.total_files),
        report.parse.as_ref().map(|p| p.total_files)
    );
    assert_eq!(roundtrip.to_json(), report.to_json());
}
