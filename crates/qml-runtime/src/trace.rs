// SPDX-License-Identifier: AGPL-3.0-only
//! Env-gated startup tracing (`KANI_TRACE_STARTUP=1`, alias `QSRS_TRACE_STARTUP`).
//!
//! When enabled, [`phase`] prints one monotonic line per startup milestone to
//! stderr, e.g. `[kani-trace] t=+123.4ms dt=45.6ms phase=qml_objects_built
//! detail=path=... objects=6232`. `t=` is elapsed since process start (or
//! since [`init_with_origin`]), `dt=` is time since the previous phase line,
//! which makes the dominant startup phase obvious from a single run.
//!
//! When disabled (the default), [`phase`] is a single cached atomic check and
//! [`timed`] runs the closure directly: no clock reads, no allocation, no
//! locking. Phase lines are also kept in memory ([`events`]) so tests and
//! diagnostics can inspect them.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, Once, OnceLock};
use std::time::Instant;

/// Environment variable enabling startup tracing (legacy `QSRS_` alias accepted).
pub const TRACE_ENV: &str = "KANI_TRACE_STARTUP";
const TRACE_ENV_ALIAS: &str = "QSRS_TRACE_STARTUP";

static INIT: Once = Once::new();
static ENABLED: AtomicBool = AtomicBool::new(false);
static ORIGIN: OnceLock<Instant> = OnceLock::new();
static LAST: Mutex<Option<Instant>> = Mutex::new(None);
static EVENTS: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Whether a `KANI_TRACE_STARTUP` value enables tracing. Pure helper for tests:
/// unset/empty/`0`/`false`/`off`/`no` (any case) disable; anything else enables.
pub fn trace_enabled_from_value(value: Option<&str>) -> bool {
    match value {
        None => false,
        Some(raw) => {
            let value = raw.trim().to_ascii_lowercase();
            !matches!(value.as_str(), "" | "0" | "false" | "off" | "no")
        }
    }
}

fn read_env_enabled() -> bool {
    if let Ok(value) = std::env::var(TRACE_ENV) {
        return trace_enabled_from_value(Some(&value));
    }
    match std::env::var(TRACE_ENV_ALIAS) {
        Ok(value) => trace_enabled_from_value(Some(&value)),
        Err(_) => false,
    }
}

fn ensure_init() {
    init_inner(None);
}

fn init_inner(origin: Option<Instant>) {
    INIT.call_once(|| {
        ENABLED.store(read_env_enabled(), Ordering::Relaxed);
        let origin = origin.unwrap_or_else(Instant::now);
        let _ = ORIGIN.set(origin);
        if let Ok(mut last) = LAST.lock() {
            *last = Some(origin);
        }
    });
}

/// Initialize the global tracer, reading `KANI_TRACE_STARTUP` and starting the
/// monotonic clock. Idempotent; the first call wins.
pub fn init() {
    ensure_init();
}

/// Initialize the global tracer with an explicit origin (the CLI passes the
/// `Instant` captured at `main` entry so `t=` starts at process start).
/// Idempotent; the first call wins.
pub fn init_with_origin(origin: Instant) {
    init_inner(Some(origin));
}

/// Whether startup tracing is enabled. The environment is read once, on first
/// use; the steady-state cost is one atomic load.
pub fn enabled() -> bool {
    ensure_init();
    ENABLED.load(Ordering::Relaxed)
}

/// Milliseconds since the tracer origin (0.0 before initialization).
pub fn elapsed_ms() -> f64 {
    ensure_init();
    ORIGIN
        .get()
        .map(|origin| origin.elapsed().as_secs_f64() * 1000.0)
        .unwrap_or(0.0)
}

/// Format one phase line. Pure helper, unit-tested.
pub fn format_phase_line(elapsed_ms: f64, delta_ms: f64, phase: &str, detail: &str) -> String {
    if detail.is_empty() {
        format!("[kani-trace] t=+{elapsed_ms:.1}ms dt={delta_ms:.1}ms phase={phase}")
    } else {
        format!("[kani-trace] t=+{elapsed_ms:.1}ms dt={delta_ms:.1}ms phase={phase} {detail}")
    }
}

/// Record a startup milestone. No-op (one atomic load) when tracing is disabled.
pub fn phase(phase: &str, detail: &str) {
    if !enabled() {
        return;
    }
    let now = Instant::now();
    let elapsed = ORIGIN
        .get()
        .map(|origin| now.duration_since(*origin).as_secs_f64() * 1000.0)
        .unwrap_or(0.0);
    let delta = match LAST.lock() {
        Ok(mut last) => {
            let delta = last
                .map(|previous| now.duration_since(previous).as_secs_f64() * 1000.0)
                .unwrap_or(elapsed);
            *last = Some(now);
            delta
        }
        Err(_) => elapsed,
    };
    let line = format_phase_line(elapsed, delta, phase, detail);
    if let Ok(mut events) = EVENTS.lock() {
        events.push(line.clone());
    }
    eprintln!("{line}");
}

/// Run `f`, stamping `phase` with its duration when tracing is enabled.
/// When disabled this is exactly `f()`.
pub fn timed<T>(phase: &str, detail: &str, f: impl FnOnce() -> T) -> T {
    if !enabled() {
        return f();
    }
    let start = Instant::now();
    let result = f();
    let took = start.elapsed().as_secs_f64() * 1000.0;
    let detail = if detail.is_empty() {
        format!("took={took:.1}ms")
    } else {
        format!("{detail} took={took:.1}ms")
    };
    self::phase(phase, &detail);
    result
}

/// Phase lines recorded so far (empty when tracing is disabled).
pub fn events() -> Vec<String> {
    EVENTS.lock().map(|events| events.clone()).unwrap_or_default()
}

/// Standalone tracer with its own origin and in-memory event log. Useful for
/// tests and embedders that do not want the process-global tracer.
pub struct StartupTracer {
    origin: Instant,
    last: Instant,
    enabled: bool,
    events: Vec<String>,
}

impl StartupTracer {
    /// Create a tracer with an explicit enable flag and a fresh origin.
    pub fn new(enabled: bool) -> Self {
        let now = Instant::now();
        Self {
            origin: now,
            last: now,
            enabled,
            events: Vec::new(),
        }
    }

    /// Create a tracer enabled from `KANI_TRACE_STARTUP`/`QSRS_TRACE_STARTUP`.
    pub fn from_env() -> Self {
        Self::new(read_env_enabled())
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    /// Milliseconds since this tracer was created.
    pub fn elapsed_ms(&self) -> f64 {
        self.origin.elapsed().as_secs_f64() * 1000.0
    }

    /// Record a phase (stored and, when enabled, printed to stderr).
    pub fn phase(&mut self, phase: &str, detail: &str) {
        if !self.enabled {
            return;
        }
        let now = Instant::now();
        let elapsed = now.duration_since(self.origin).as_secs_f64() * 1000.0;
        let delta = now.duration_since(self.last).as_secs_f64() * 1000.0;
        self.last = now;
        let line = format_phase_line(elapsed, delta, phase, detail);
        self.events.push(line.clone());
        eprintln!("{line}");
    }

    /// Run `f`, stamping `phase` with its duration when enabled.
    pub fn timed<T>(&mut self, phase: &str, detail: &str, f: impl FnOnce() -> T) -> T {
        if !self.enabled {
            return f();
        }
        let start = Instant::now();
        let result = f();
        let took = start.elapsed().as_secs_f64() * 1000.0;
        let detail = if detail.is_empty() {
            format!("took={took:.1}ms")
        } else {
            format!("{detail} took={took:.1}ms")
        };
        self.phase(phase, &detail);
        result
    }

    pub fn events(&self) -> &[String] {
        &self.events
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enabled_values() {
        assert!(!trace_enabled_from_value(None));
        assert!(!trace_enabled_from_value(Some("")));
        assert!(!trace_enabled_from_value(Some("  ")));
        assert!(!trace_enabled_from_value(Some("0")));
        assert!(!trace_enabled_from_value(Some("false")));
        assert!(!trace_enabled_from_value(Some("FALSE")));
        assert!(!trace_enabled_from_value(Some("off")));
        assert!(!trace_enabled_from_value(Some("No")));
        assert!(trace_enabled_from_value(Some("1")));
        assert!(trace_enabled_from_value(Some("true")));
        assert!(trace_enabled_from_value(Some("yes")));
        assert!(trace_enabled_from_value(Some("on")));
    }

    #[test]
    fn format_line_with_and_without_detail() {
        assert_eq!(
            format_phase_line(12.34, 5.6, "qml_parse", "path=/x.qml"),
            "[kani-trace] t=+12.3ms dt=5.6ms phase=qml_parse path=/x.qml"
        );
        assert_eq!(
            format_phase_line(0.0, 0.0, "start", ""),
            "[kani-trace] t=+0.0ms dt=0.0ms phase=start"
        );
    }

    #[test]
    fn standalone_tracer_records_in_order_when_enabled() {
        let mut tracer = StartupTracer::new(true);
        tracer.phase("first", "a=1");
        tracer.phase("second", "");
        assert_eq!(tracer.events().len(), 2);
        assert!(tracer.events()[0].contains("phase=first"));
        assert!(tracer.events()[0].contains("a=1"));
        assert!(tracer.events()[1].contains("phase=second"));
        assert!(tracer.elapsed_ms() >= 0.0);
    }

    #[test]
    fn standalone_tracer_is_silent_when_disabled() {
        let mut tracer = StartupTracer::new(false);
        tracer.phase("never", "detail");
        let value = tracer.timed("never", "", || 42);
        assert_eq!(value, 42);
        assert!(tracer.events().is_empty());
    }

    #[test]
    fn timed_returns_value_and_stamps_when_enabled() {
        let mut tracer = StartupTracer::new(true);
        let value = tracer.timed("work", "n=1", || 7);
        assert_eq!(value, 7);
        assert_eq!(tracer.events().len(), 1);
        assert!(tracer.events()[0].contains("phase=work"));
        assert!(tracer.events()[0].contains("took="));
    }

    #[test]
    fn global_phase_is_safe_regardless_of_env() {
        // The process-global tracer reads the env once; in test binaries the
        // variable is normally unset (disabled). Either way this must not panic
        // and elapsed must be monotonic non-negative.
        phase("test_phase", "probe=1");
        assert!(elapsed_ms() >= 0.0);
        let _ = enabled();
        let _ = events();
    }
}
