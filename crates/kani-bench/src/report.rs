// SPDX-License-Identifier: AGPL-3.0-only
//! Human-readable rendering of benchmark reports.

use std::fmt::Write;

use crate::BenchReport;

fn format_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    let value = bytes as f64;
    if value >= KIB * KIB * KIB {
        format!("{:.2} GiB", value / (KIB * KIB * KIB))
    } else if value >= KIB * KIB {
        format!("{:.2} MiB", value / (KIB * KIB))
    } else if value >= KIB {
        format!("{:.1} KiB", value / KIB)
    } else {
        format!("{bytes} B")
    }
}

fn opt_f64(value: f64) -> String {
    if value.is_finite() {
        format!("{value:.2}")
    } else {
        "n/a".to_string()
    }
}

/// Render the complete report as concise human-readable tables.
pub fn render_human(report: &BenchReport) -> String {
    let mut out = String::new();
    let _ = writeln!(
        out,
        "{} {} — mode={} runs={} frames={}",
        report.tool, report.tool_version, report.mode, report.runs, report.frames
    );
    let env = &report.environment;
    let _ = writeln!(
        out,
        "environment: {} ({} {}), CPU: {} ({} threads), RAM: {}",
        env.os,
        env.arch,
        env.kernel,
        env.cpu_model,
        env.cpu_threads,
        format_bytes(env.memory_total_bytes)
    );
    let _ = writeln!(
        out,
        "toolchain: {} ({})",
        env.rustc, env.build_profile
    );
    if let Some(adapter) = &env.adapter {
        let _ = writeln!(
            out,
            "adapter: {} | backend={} | type={} | driver={} {}",
            adapter.name, adapter.backend, adapter.device_type, adapter.driver, adapter.driver_info
        );
    } else {
        let _ = writeln!(out, "adapter: none (renderer benchmarks skipped or not run)");
    }

    if let Some(parse) = &report.parse {
        let _ = writeln!(out, "\n== Corpus parsing (read + parse) ==");
        let _ = writeln!(
            out,
            "{:<15} {:>6} {:>11} {:>11} {:>10} {:>9} {:>8} {:>8}",
            "corpus", "files", "bytes", "median ms", "files/s", "MB/s", "failures", "status"
        );
        for corpus in &parse.corpora {
            let status = if corpus.present { "ok" } else { "skipped" };
            let _ = writeln!(
                out,
                "{:<15} {:>6} {:>11} {:>11} {:>10.0} {:>9.2} {:>8} {:>8}",
                corpus.label,
                corpus.files,
                corpus.bytes,
                opt_f64(corpus.elapsed_ms_median),
                corpus.files_per_s,
                corpus.mb_per_s,
                corpus.failures,
                status
            );
        }
        let _ = writeln!(
            out,
            "total: {} files, {} bytes ({}), median {} ms, {:.0} files/s, {:.2} MB/s, {} failures",
            parse.total_files,
            parse.total_bytes,
            format_bytes(parse.total_bytes),
            opt_f64(parse.elapsed_ms_median),
            parse.files_per_s,
            parse.mb_per_s,
            parse.total_failures
        );
    }

    if let Some(startup) = &report.startup {
        let _ = writeln!(out, "\n== QML startup / persistent cache ==");
        let _ = writeln!(
            out,
            "{:<17} {:<5} {:>5} {:>10} {:>7} {:>8} {:>6} {:>6} {:>7} {:>7} {:>10} {:>10}",
            "fixture",
            "phase",
            "runs",
            "median ms",
            "objects",
            "bindings",
            "timers",
            "hits",
            "misses",
            "parses",
            "bytes r/w",
            "peak RSS"
        );
        for fixture in &startup.fixtures {
            for (phase, variant) in [("cold", &fixture.cold), ("warm", &fixture.warm)] {
                match variant {
                    Some(v) => {
                        let _ = writeln!(
                            out,
                            "{:<17} {:<5} {:>5} {:>10} {:>7} {:>8} {:>6} {:>6} {:>7} {:>7} {:>10} {:>10}",
                            fixture.label,
                            phase,
                            v.runs,
                            opt_f64(v.ms_median),
                            v.objects,
                            v.bindings,
                            v.timers,
                            v.cache.hits,
                            v.cache.misses,
                            v.cache.parses,
                            format!("{}/{}", format_bytes(v.cache.bytes_read), format_bytes(v.cache.bytes_written)),
                            format_bytes(v.peak_rss_bytes)
                        );
                    }
                    None => {
                        let _ = writeln!(
                            out,
                            "{:<17} {:<5} {:>5} {:>10} {:>7} {:>8} {:>6} {:>6} {:>7} {:>7} {:>10} {:>10}",
                            fixture.label, phase, 0, "n/a", "-", "-", "-", "-", "-", "-", "-", "-"
                        );
                    }
                }
            }
            if let Some(reason) = &fixture.skipped_reason {
                let _ = writeln!(out, "  skipped {}: {}", fixture.label, reason);
            }
        }
    }

    if let Some(async_section) = &report.async_loader {
        let _ = writeln!(
            out,
            "\n== Async Loader time-slicing ({} child items) ==",
            async_section.workload_children
        );
        let _ = writeln!(
            out,
            "{:<6} {:>6} {:>6} {:>6} {:>7} {:>8} {:>7} {:>10} {:>7}",
            "kind", "budget", "ticks", "pauses", "max obj", "avg obj", "objects", "median ms", "ready"
        );
        for case in &async_section.cases {
            let _ = writeln!(
                out,
                "{:<6} {:>6} {:>6} {:>6} {:>7} {:>8.2} {:>7} {:>10} {:>7}",
                case.kind,
                case.budget,
                case.ticks,
                case.pauses,
                case.max_objects_per_tick,
                case.avg_objects_per_tick,
                case.total_objects,
                opt_f64(case.elapsed_ms_median),
                case.final_ready
            );
            if !case.per_tick_objects.is_empty() {
                let shown: Vec<String> = case
                    .per_tick_objects
                    .iter()
                    .take(80)
                    .map(|n| n.to_string())
                    .collect();
                let suffix = if case.per_tick_objects.len() > 80 {
                    ", ..."
                } else {
                    ""
                };
                let _ = writeln!(out, "  per-tick objects: {}{}", shown.join(","), suffix);
            }
        }
        let pause = &async_section.pause_resume;
        let _ = writeln!(
            out,
            "pause/resume: {} paused tick(s) (objects={}, progress={:.3}) then budget {} completed in {} tick(s), ready={}, paused {} ms, resumed {} ms",
            pause.paused_ticks,
            pause.objects_while_paused,
            pause.progress_while_paused,
            pause.budget_after_resume,
            pause.resumed_ticks,
            pause.final_ready,
            opt_f64(pause.paused_ms_median),
            opt_f64(pause.resumed_ms_median)
        );
    }

    if let Some(render) = &report.render {
        let _ = writeln!(out, "\n== Headless wgpu renderer ==");
        if !render.available {
            let _ = writeln!(
                out,
                "skipped: {}",
                render.skip_reason.as_deref().unwrap_or("unavailable")
            );
        } else {
            if let Some(adapter) = &render.adapter {
                let _ = writeln!(
                    out,
                    "adapter: {} | backend={} | type={} | driver={} {}",
                    adapter.name,
                    adapter.backend,
                    adapter.device_type,
                    adapter.driver,
                    adapter.driver_info
                );
            }
            let _ = writeln!(
                out,
                "scene: {}x{}, {} nodes, {} frames x {} runs",
                render.width, render.height, render.scene_nodes, render.frames_per_run, render.runs
            );
            let _ = writeln!(
                out,
                "timing: first frame {} ms, median {} ms/frame ({} FPS)",
                opt_f64(render.first_frame_ms),
                opt_f64(render.ms_per_frame_median),
                opt_f64(render.fps)
            );
            let _ = writeln!(
                out,
                "gpu: draw_calls={}, textures={}, texture_bytes={} ({}), vram_estimate={} ({}), rss={} ({})",
                render.draw_calls,
                render.textures,
                render.texture_bytes,
                format_bytes(render.texture_bytes),
                render.vram_estimate_bytes,
                format_bytes(render.vram_estimate_bytes),
                render.rss_bytes,
                format_bytes(render.rss_bytes)
            );
            let stats = &render.stats;
            let _ = writeln!(
                out,
                "caches: glyph={} peak={} evictions={} | atlas={} peak={} pages={} | image_cpu={} peak={} evictions={} | image_gpu={} evictions={} | layer_pool={} | cached={}",
                format_bytes(stats.glyph_cache_bytes),
                format_bytes(stats.glyph_cache_peak_bytes),
                stats.glyph_cache_evictions,
                format_bytes(stats.glyph_atlas_bytes),
                format_bytes(stats.glyph_atlas_peak_bytes),
                stats.glyph_atlas_pages,
                format_bytes(stats.image_cache_bytes),
                format_bytes(stats.image_cache_peak_bytes),
                stats.image_cache_evictions,
                format_bytes(stats.texture_cache_bytes),
                stats.texture_cache_evictions,
                format_bytes(stats.layer_pool_bytes),
                format_bytes(render.caches.cached_bytes)
            );
        }
    }

    if let Some(memory) = &report.memory {
        let _ = writeln!(out, "\n== Renderer memory / cache bounds ==");
        if !memory.available {
            let _ = writeln!(
                out,
                "skipped: {}",
                memory.skip_reason.as_deref().unwrap_or("unavailable")
            );
        } else {
            if let Some(stress) = &memory.stress {
                let b = &stress.before_reclaim;
                let a = &stress.after_reclaim;
                let _ = writeln!(
                    out,
                    "stress: {}x{}, {} nodes x {} frame(s), freed {} (cached delta {})",
                    stress.width,
                    stress.height,
                    stress.nodes,
                    stress.frames,
                    format_bytes(stress.reclaim_freed_bytes),
                    format_bytes(stress.cached_bytes_delta)
                );
                let _ = writeln!(
                    out,
                    "{:<12} {:>12} {:>12}",
                    "cache", "before", "after"
                );
                let rows: [(&str, u64, u64); 7] = [
                    ("cached", b.caches.cached_bytes, a.caches.cached_bytes),
                    (
                        "glyph_cpu",
                        b.stats.glyph_cache_bytes,
                        a.stats.glyph_cache_bytes,
                    ),
                    (
                        "glyph_atlas",
                        b.stats.glyph_atlas_bytes,
                        a.stats.glyph_atlas_bytes,
                    ),
                    (
                        "glyph_peak",
                        b.stats.glyph_cache_peak_bytes,
                        a.stats.glyph_cache_peak_bytes,
                    ),
                    (
                        "image_cpu",
                        b.stats.image_cache_bytes,
                        a.stats.image_cache_bytes,
                    ),
                    (
                        "image_gpu",
                        b.stats.texture_cache_bytes,
                        a.stats.texture_cache_bytes,
                    ),
                    (
                        "layer_pool",
                        b.stats.layer_pool_bytes,
                        a.stats.layer_pool_bytes,
                    ),
                ];
                for (name, before, after) in rows {
                    let _ = writeln!(
                        out,
                        "{:<12} {:>12} {:>12}",
                        name,
                        format_bytes(before),
                        format_bytes(after)
                    );
                }
                let _ = writeln!(
                    out,
                    "peaks: glyph_cache={}, glyph_atlas={}, image_cache={}, layers acquired/recycled={}/{}",
                    format_bytes(b.stats.glyph_cache_peak_bytes),
                    format_bytes(b.stats.glyph_atlas_peak_bytes),
                    format_bytes(b.stats.image_cache_peak_bytes),
                    b.stats.layers_acquired,
                    b.stats.layers_recycled
                );
            }
            if let Some(bounds) = &memory.bounds {
                let limits = &bounds.limits;
                let stats = &bounds.before_reclaim.stats;
                let _ = writeln!(
                    out,
                    "bounds: within_limits={} (glyph={}, atlas={}, image={}, texture={}, layers={})",
                    bounds.within_limits,
                    bounds.glyph_cache_within,
                    bounds.glyph_atlas_within,
                    bounds.image_cache_within,
                    bounds.texture_cache_within,
                    bounds.layer_pool_within
                );
                let _ = writeln!(
                    out,
                    "  observed glyph={}/{} atlas={}/{} image={}/{} texture={}/{} layers={}/{}; evictions glyph={} image={} texture={}",
                    format_bytes(stats.glyph_cache_bytes),
                    format_bytes(limits.glyph_cache_max_bytes as u64),
                    format_bytes(stats.glyph_atlas_bytes),
                    format_bytes(limits.atlas_max_bytes as u64),
                    format_bytes(stats.image_cache_bytes),
                    format_bytes(limits.image_max_bytes),
                    format_bytes(stats.texture_cache_bytes),
                    format_bytes(limits.image_max_texture_bytes),
                    format_bytes(stats.layer_pool_bytes),
                    format_bytes(limits.layer_pool_max_bytes),
                    stats.glyph_cache_evictions,
                    stats.image_cache_evictions,
                    stats.texture_cache_evictions
                );
                let _ = writeln!(
                    out,
                    "  tight-bounds reclaim freed {} (cached {} -> {})",
                    format_bytes(bounds.reclaim_freed_bytes),
                    format_bytes(bounds.before_reclaim.caches.cached_bytes),
                    format_bytes(bounds.after_reclaim.caches.cached_bytes)
                );
            }
            if let Some(soak) = &memory.soak {
                let _ = writeln!(
                    out,
                    "soak: {} cycle(s) x {} frame(s), {} nodes, within_bounds={} (stable={}, video={}/{})",
                    soak.cycles,
                    soak.frames_per_cycle,
                    soak.nodes,
                    soak.within_bounds,
                    soak.stable_counts,
                    soak.video_textures,
                    soak.video_texture_max
                );
                let _ = writeln!(
                    out,
                    "  textures {} -> max {} (+{}), texture bytes {} -> max {} (+{}), vram {} -> max {} (+{}), layer pool {}, video uploads {} skipped {}",
                    soak.baseline_textures,
                    soak.max_textures,
                    soak.texture_growth,
                    format_bytes(soak.baseline_texture_bytes),
                    format_bytes(soak.max_texture_bytes),
                    format_bytes(soak.texture_bytes_growth),
                    format_bytes(soak.baseline_vram_estimate_bytes),
                    format_bytes(soak.max_vram_estimate_bytes),
                    format_bytes(soak.vram_estimate_growth),
                    format_bytes(soak.layer_pool_bytes),
                    soak.video_frames_uploaded,
                    soak.video_frames_skipped
                );
                let _ = writeln!(
                    out,
                    "  RSS {} -> {} (delta {})",
                    format_bytes(soak.rss_before_bytes),
                    format_bytes(soak.rss_after_bytes),
                    format_bytes(soak.rss_growth_bytes)
                );
            }
        }
    }

    if let Some(footprint) = &report.footprint {
        let _ = writeln!(out, "\n== Footprint ==");
        let binary = &footprint.binary;
        if binary.present {
            let _ = writeln!(
                out,
                "binary: {} — {} ({} bytes), ldd deps={} (available={}), Qt present={}",
                binary.path,
                format_bytes(binary.size_bytes),
                binary.size_bytes,
                binary.ldd_dependency_count,
                binary.ldd_available,
                binary.has_qt
            );
            if binary.has_qt {
                let _ = writeln!(out, "  Qt libraries: {}", binary.qt_libraries.join(", "));
            }
        } else {
            let _ = writeln!(
                out,
                "binary: not found ({})",
                if binary.path.is_empty() {
                    "<unset>"
                } else {
                    &binary.path
                }
            );
        }
        let qt = &footprint.qt_bundle_reference;
        let _ = writeln!(
            out,
            "old Qt bundle reference: {} ({} bytes, source={})",
            format_bytes(qt.bytes),
            qt.bytes,
            qt.source
        );
        if let Some(ratio) = footprint.binary_vs_qt_bundle {
            let _ = writeln!(
                out,
                "binary / old Qt bundle: {:.3}x ({:.1}% of reference)",
                ratio,
                ratio * 100.0
            );
        }
        let source = &footprint.source;
        let _ = writeln!(
            out,
            "source: {} crates, {} files / {} lines (rust {} files/{} lines, qml {} files/{} lines, wgsl {} files/{} lines)",
            source.crates,
            source.total_source_files,
            source.total_source_lines,
            source.rust_files,
            source.rust_lines,
            source.qml_files,
            source.qml_lines,
            source.wgsl_files,
            source.wgsl_lines
        );
    }

    out
}
