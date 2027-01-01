// SPDX-License-Identifier: AGPL-3.0-only
//! Lightweight frame-path counters for diagnosing active-frame CPU cost.
//!
//! Enabled with `KANI_TRACE_FRAMES=1` (checked once, cached in an atomic).
//! When disabled every helper is a single atomic load and the live loop
//! keeps no per-frame allocation beyond the counters themselves. When
//! enabled, hosts record ticks, presents (per window), scene builds/reuses
//! and upload bytes; [`FrameStats::log_if_due`] prints a one-line summary
//! roughly every second to stderr and [`snapshot`] exposes the raw numbers
//! to tests.

use std::sync::OnceLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

pub const TRACE_FRAMES_ENV: &str = "KANI_TRACE_FRAMES";

static ENABLED: OnceLock<bool> = OnceLock::new();

/// Whether `KANI_TRACE_FRAMES` enables frame tracing. Pure helper.
pub fn trace_frames_enabled_from_value(value: Option<&str>) -> bool {
    match value {
        None => false,
        Some(raw) => {
            let value = raw.trim().to_ascii_lowercase();
            !matches!(value.as_str(), "" | "0" | "false" | "off" | "no")
        }
    }
}

/// Whether frame tracing is enabled (env read once, cached).
pub fn enabled() -> bool {
    *ENABLED.get_or_init(|| {
        trace_frames_enabled_from_value(std::env::var(TRACE_FRAMES_ENV).ok().as_deref())
    })
}

static TICKS: AtomicU64 = AtomicU64::new(0);
static WAITS: AtomicU64 = AtomicU64::new(0);
static WAYLAND_READY: AtomicU64 = AtomicU64::new(0);
static WAKEUPS: AtomicU64 = AtomicU64::new(0);
static TIMEOUTS: AtomicU64 = AtomicU64::new(0);
static SCENE_BUILDS: AtomicU64 = AtomicU64::new(0);
static SCENE_REUSES: AtomicU64 = AtomicU64::new(0);
static PRESENTS: AtomicU64 = AtomicU64::new(0);
static PRESENT_SKIPS: AtomicU64 = AtomicU64::new(0);
static UPLOAD_BYTES: AtomicU64 = AtomicU64::new(0);
static VIDEO_UPLOADS: AtomicU64 = AtomicU64::new(0);
static VIDEO_SKIPS: AtomicU64 = AtomicU64::new(0);
static DIRTY_GLOBAL: AtomicU64 = AtomicU64::new(0);
static DIRTY_OBJECTS: AtomicU64 = AtomicU64::new(0);
static FLUSH_MS: AtomicU64 = AtomicU64::new(0);
static BUILD_MS: AtomicU64 = AtomicU64::new(0);
static RENDER_MS: AtomicU64 = AtomicU64::new(0);

fn add(counter: &AtomicU64, value: u64) {
    if ENABLED.get().copied().unwrap_or(false) {
        counter.fetch_add(value, Ordering::Relaxed);
    }
}

fn load(counter: &AtomicU64) -> u64 {
    counter.load(Ordering::Relaxed)
}

fn add_ms(counter: &AtomicU64, duration: std::time::Duration) {
    if ENABLED.get().copied().unwrap_or(false) {
        counter.fetch_add(duration.as_millis() as u64, Ordering::Relaxed);
    }
}

/// Raw counter snapshot.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FrameStatsSnapshot {
    pub ticks: u64,
    pub waits: u64,
    pub wayland_ready: u64,
    pub wakeups: u64,
    pub timeouts: u64,
    pub scene_builds: u64,
    pub scene_reuses: u64,
    pub presents: u64,
    pub present_skips: u64,
    pub upload_bytes: u64,
    pub video_uploads: u64,
    pub video_skips: u64,
    pub dirty_global: u64,
    pub dirty_objects: u64,
    pub flush_ms: u64,
    pub build_ms: u64,
    pub render_ms: u64,
}

pub fn snapshot() -> FrameStatsSnapshot {
    FrameStatsSnapshot {
        ticks: load(&TICKS),
        waits: load(&WAITS),
        wayland_ready: load(&WAYLAND_READY),
        wakeups: load(&WAKEUPS),
        timeouts: load(&TIMEOUTS),
        scene_builds: load(&SCENE_BUILDS),
        scene_reuses: load(&SCENE_REUSES),
        presents: load(&PRESENTS),
        present_skips: load(&PRESENT_SKIPS),
        upload_bytes: load(&UPLOAD_BYTES),
        video_uploads: load(&VIDEO_UPLOADS),
        video_skips: load(&VIDEO_SKIPS),
        dirty_global: load(&DIRTY_GLOBAL),
        dirty_objects: load(&DIRTY_OBJECTS),
        flush_ms: load(&FLUSH_MS),
        build_ms: load(&BUILD_MS),
        render_ms: load(&RENDER_MS),
    }
}

/// Reset all counters (tests / diagnostics).
pub fn reset() {
    for counter in [
        &TICKS,
        &WAITS,
        &WAYLAND_READY,
        &WAKEUPS,
        &TIMEOUTS,
        &SCENE_BUILDS,
        &SCENE_REUSES,
        &PRESENTS,
        &PRESENT_SKIPS,
        &UPLOAD_BYTES,
        &VIDEO_UPLOADS,
        &VIDEO_SKIPS,
        &DIRTY_GLOBAL,
        &DIRTY_OBJECTS,
        &FLUSH_MS,
        &BUILD_MS,
        &RENDER_MS,
    ] {
        counter.store(0, Ordering::Relaxed);
    }
}

/// Format one interval summary line. Pure helper.
pub fn format_line(s: &FrameStatsSnapshot, elapsed_s: f64) -> String {
    let per_sec = |n: u64| -> f64 {
        if elapsed_s > 0.0 {
            n as f64 / elapsed_s
        } else {
            0.0
        }
    };
    format!(
        "[kani-frames] ticks/s={:.1} waits/s={:.1} (wl={} wake={} timeout={}) scene_builds/s={:.1} reuses/s={:.1} presents/s={:.1} skips/s={:.1} upload={:.1}MB/s video_up={} video_skip={} dirty_global={} dirty_obj={} flush_ms={} build_ms={} render_ms={}",
        per_sec(s.ticks),
        per_sec(s.waits),
        s.wayland_ready,
        s.wakeups,
        s.timeouts,
        per_sec(s.scene_builds),
        per_sec(s.scene_reuses),
        per_sec(s.presents),
        per_sec(s.present_skips),
        per_sec(s.upload_bytes) / (1024.0 * 1024.0),
        s.video_uploads,
        s.video_skips,
        s.dirty_global,
        s.dirty_objects,
        s.flush_ms,
        s.build_ms,
        s.render_ms,
    )
}

/// Aggregator owned by a host loop; call [`FrameStats::log_if_due`] once
/// per iteration with the elapsed-wall-clock anchor.
#[derive(Debug, Default)]
pub struct FrameStats {
    last_log: Option<Instant>,
    last_snapshot: FrameStatsSnapshot,
}

impl FrameStats {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn on_tick(&mut self) {
        add(&TICKS, 1);
    }

    pub fn on_wait(&mut self, outcome: &str) {
        add(&WAITS, 1);
        match outcome {
            "wayland" => add(&WAYLAND_READY, 1),
            "wakeup" => add(&WAKEUPS, 1),
            _ => add(&TIMEOUTS, 1),
        }
    }

    pub fn on_scene_build(&mut self, duration: std::time::Duration) {
        add(&SCENE_BUILDS, 1);
        add_ms(&BUILD_MS, duration);
    }

    pub fn on_scene_reuse(&mut self) {
        add(&SCENE_REUSES, 1);
    }

    pub fn on_present(&mut self, duration: std::time::Duration) {
        add(&PRESENTS, 1);
        add_ms(&RENDER_MS, duration);
    }

    pub fn on_present_skip(&mut self) {
        add(&PRESENT_SKIPS, 1);
    }

    pub fn on_flush(&mut self, duration: std::time::Duration) {
        add_ms(&FLUSH_MS, duration);
    }

    pub fn on_upload_bytes(&mut self, bytes: u64) {
        add(&UPLOAD_BYTES, bytes);
    }

    pub fn on_video_upload(&mut self) {
        add(&VIDEO_UPLOADS, 1);
    }

    pub fn on_video_skip(&mut self) {
        add(&VIDEO_SKIPS, 1);
    }

    pub fn on_dirty_global(&mut self) {
        add(&DIRTY_GLOBAL, 1);
    }

    pub fn on_dirty_object(&mut self) {
        add(&DIRTY_OBJECTS, 1);
    }

    /// Print an interval summary about every second when tracing is on.
    pub fn log_if_due(&mut self) {
        if !enabled() {
            return;
        }
        let now = Instant::now();
        let due = match self.last_log {
            Some(last) => now.duration_since(last) >= std::time::Duration::from_secs(1),
            None => true,
        };
        if !due {
            return;
        }
        let current = snapshot();
        let elapsed_s = match self.last_log {
            Some(last) => now.duration_since(last).as_secs_f64(),
            None => 1.0,
        };
        let delta = FrameStatsSnapshot {
            ticks: current.ticks.saturating_sub(self.last_snapshot.ticks),
            waits: current.waits.saturating_sub(self.last_snapshot.waits),
            wayland_ready: current
                .wayland_ready
                .saturating_sub(self.last_snapshot.wayland_ready),
            wakeups: current.wakeups.saturating_sub(self.last_snapshot.wakeups),
            timeouts: current.timeouts.saturating_sub(self.last_snapshot.timeouts),
            scene_builds: current
                .scene_builds
                .saturating_sub(self.last_snapshot.scene_builds),
            scene_reuses: current
                .scene_reuses
                .saturating_sub(self.last_snapshot.scene_reuses),
            presents: current.presents.saturating_sub(self.last_snapshot.presents),
            present_skips: current
                .present_skips
                .saturating_sub(self.last_snapshot.present_skips),
            upload_bytes: current
                .upload_bytes
                .saturating_sub(self.last_snapshot.upload_bytes),
            video_uploads: current
                .video_uploads
                .saturating_sub(self.last_snapshot.video_uploads),
            video_skips: current
                .video_skips
                .saturating_sub(self.last_snapshot.video_skips),
            dirty_global: current
                .dirty_global
                .saturating_sub(self.last_snapshot.dirty_global),
            dirty_objects: current
                .dirty_objects
                .saturating_sub(self.last_snapshot.dirty_objects),
            flush_ms: current.flush_ms.saturating_sub(self.last_snapshot.flush_ms),
            build_ms: current.build_ms.saturating_sub(self.last_snapshot.build_ms),
            render_ms: current
                .render_ms
                .saturating_sub(self.last_snapshot.render_ms),
        };
        eprintln!("{}", format_line(&delta, elapsed_s));
        self.last_snapshot = current;
        self.last_log = Some(now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn env_value_parsing() {
        assert!(!trace_frames_enabled_from_value(None));
        assert!(!trace_frames_enabled_from_value(Some("")));
        assert!(!trace_frames_enabled_from_value(Some("0")));
        assert!(!trace_frames_enabled_from_value(Some("false")));
        assert!(trace_frames_enabled_from_value(Some("1")));
        assert!(trace_frames_enabled_from_value(Some("yes")));
    }

    #[test]
    fn format_line_includes_rates() {
        let snap = FrameStatsSnapshot {
            ticks: 60,
            presents: 30,
            ..Default::default()
        };
        let line = format_line(&snap, 1.0);
        assert!(line.contains("ticks/s=60.0"), "{line}");
        assert!(line.contains("presents/s=30.0"), "{line}");
    }
}
