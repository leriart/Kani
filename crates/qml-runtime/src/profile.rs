//! Opt-in, low-overhead profiling counters for binding/JS evaluation.
//!
//! Enabled with `KANI_PROFILE_BINDINGS=1` (checked once, cached in an
//! atomic). When disabled every helper is a single atomic load and the
//! timers are never started, so production code pays ~nothing. When
//! enabled, `flush()` brackets its sub-phases and `evaluate_binding`
//! brackets the JS evaluation and cycle check; totals are printed to
//! stderr at the end of each `flush()` (cumulative since process start)
//! and can be read from tests via [`snapshot`].

use std::sync::atomic::AtomicU64;
use std::sync::atomic::Ordering;
use std::sync::OnceLock;
use std::time::Instant;

static ENABLED: OnceLock<bool> = OnceLock::new();

pub fn enabled() -> bool {
    *ENABLED.get_or_init(|| {
        std::env::var("KANI_PROFILE_BINDINGS")
            .map(|v| !matches!(v.trim().to_ascii_lowercase().as_str(), "" | "0" | "false" | "off" | "no"))
            .unwrap_or(false)
    })
}

pub static FLUSH_CALLS: AtomicU64 = AtomicU64::new(0);
pub static FLUSH_TOTAL_NS: AtomicU64 = AtomicU64::new(0);
pub static BINDING_EVAL_CALLS: AtomicU64 = AtomicU64::new(0);
pub static BINDING_EVAL_JS_NS: AtomicU64 = AtomicU64::new(0);
pub static BINDING_CYCLE_NS: AtomicU64 = AtomicU64::new(0);
pub static BINDING_CYCLE_VISITED: AtomicU64 = AtomicU64::new(0);
pub static DISPATCH_CALLS: AtomicU64 = AtomicU64::new(0);
pub static DISPATCH_NS: AtomicU64 = AtomicU64::new(0);
pub static GEOMETRY_CALLS: AtomicU64 = AtomicU64::new(0);
pub static GEOMETRY_NS: AtomicU64 = AtomicU64::new(0);
pub static CONTAINER_CALLS: AtomicU64 = AtomicU64::new(0);
pub static CONTAINER_NS: AtomicU64 = AtomicU64::new(0);
pub static STATE_SYNC_CALLS: AtomicU64 = AtomicU64::new(0);
pub static STATE_SYNC_NS: AtomicU64 = AtomicU64::new(0);
pub static HANDLER_CALLS: AtomicU64 = AtomicU64::new(0);
pub static HANDLER_NS: AtomicU64 = AtomicU64::new(0);
pub static DEFERRED_NS: AtomicU64 = AtomicU64::new(0);
pub static DESTROY_CALLS: AtomicU64 = AtomicU64::new(0);
pub static DESTROY_NS: AtomicU64 = AtomicU64::new(0);
pub static FLUSH_STEP_LIMIT_HITS: AtomicU64 = AtomicU64::new(0);
pub static SIGNALS_DISPATCHED: AtomicU64 = AtomicU64::new(0);
pub static SIGNALS_QUEUED: AtomicU64 = AtomicU64::new(0);
pub static PROP_CHANGES: AtomicU64 = AtomicU64::new(0);
pub static LOOKUP_ID_CALLS: AtomicU64 = AtomicU64::new(0);
pub static LOOKUP_ID_NS: AtomicU64 = AtomicU64::new(0);
pub static LOOKUP_ID_PARENTS_VISITED: AtomicU64 = AtomicU64::new(0);
pub static LOOKUP_ID_SCOPE_CHAIN_VISITED: AtomicU64 = AtomicU64::new(0);
pub static LOOKUP_ID_IMPORTS_NS: AtomicU64 = AtomicU64::new(0);
pub static LOOKUP_ID_NAMESPACE_NS: AtomicU64 = AtomicU64::new(0);
pub static LOOKUP_ID_DYNAMIC_COMMON_NS: AtomicU64 = AtomicU64::new(0);
pub static LOOKUP_ID_ATTACHED_NS: AtomicU64 = AtomicU64::new(0);
pub static READ_PROP_CALLS: AtomicU64 = AtomicU64::new(0);
pub static READ_PROP_NS: AtomicU64 = AtomicU64::new(0);
pub static VIEW_OWNER_CALLS: AtomicU64 = AtomicU64::new(0);
pub static VIEW_OWNER_OBJECTS_SCANNED: AtomicU64 = AtomicU64::new(0);
pub static VIEW_OWNER_NS: AtomicU64 = AtomicU64::new(0);
pub static PARSE_PROGRAM_NS: AtomicU64 = AtomicU64::new(0);
pub static PARSE_PROGRAM_CALLS: AtomicU64 = AtomicU64::new(0);
pub static PARSE_CACHE_HITS: AtomicU64 = AtomicU64::new(0);
pub static INTERP_EVAL_EXPR_CALLS: AtomicU64 = AtomicU64::new(0);
pub static JS_CALL_DEPTH_MAX: AtomicU64 = AtomicU64::new(0);

fn add(counter: &AtomicU64, value: u64) {
    if ENABLED.get().copied().unwrap_or(false) {
        counter.fetch_add(value, Ordering::Relaxed);
    }
}

pub fn inc(counter: &AtomicU64) {
    add(counter, 1);
}

/// Timing guard: only reads the clock when profiling is enabled.
pub struct Guard {
    start: Option<Instant>,
    counter: &'static AtomicU64,
}

impl Guard {
    pub fn start(counter: &'static AtomicU64) -> Self {
        Self {
            start: if enabled() { Some(Instant::now()) } else { None },
            counter,
        }
    }
}

impl Drop for Guard {
    fn drop(&mut self) {
        if let Some(start) = self.start.take() {
            self.counter
                .fetch_add(start.elapsed().as_nanos() as u64, Ordering::Relaxed);
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProfileSnapshot {
    pub flush_calls: u64,
    pub flush_total_ms: f64,
    pub binding_evals: u64,
    pub binding_js_ms: f64,
    pub binding_cycle_ms: f64,
    pub binding_cycle_visited_total: u64,
    pub binding_cycle_visited_per_eval: f64,
    pub dispatch_calls: u64,
    pub dispatch_ms: f64,
    pub geometry_calls: u64,
    pub geometry_ms: f64,
    pub container_calls: u64,
    pub container_ms: f64,
    pub state_sync_calls: u64,
    pub state_sync_ms: f64,
    pub handler_calls: u64,
    pub handler_ms: f64,
    pub deferred_ms: f64,
    pub destroy_calls: u64,
    pub destroy_ms: f64,
    pub signals_dispatched: u64,
    pub signals_queued: u64,
    pub prop_changes: u64,
    pub lookup_id_calls: u64,
    pub lookup_id_ms: f64,
    pub lookup_id_parents_per_call: f64,
    pub lookup_id_scope_chain_per_call: f64,
    pub lookup_id_imports_ms: f64,
    pub lookup_id_namespace_ms: f64,
    pub lookup_id_dynamic_common_ms: f64,
    pub lookup_id_attached_ms: f64,
    pub read_prop_calls: u64,
    pub read_prop_ms: f64,
    pub view_owner_calls: u64,
    pub view_owner_objects_scanned_total: u64,
    pub view_owner_objects_scanned_per_call: f64,
    pub view_owner_ms: f64,
    pub parse_program_calls: u64,
    pub parse_program_ms: f64,
    pub parse_cache_hits: u64,
    pub interp_eval_expr_calls: u64,
}

fn ms(counter: &AtomicU64) -> f64 {
    counter.load(Ordering::Relaxed) as f64 / 1_000_000.0
}

pub fn snapshot() -> ProfileSnapshot {
    let binding_evals = BINDING_EVAL_CALLS.load(Ordering::Relaxed);
    let visited = BINDING_CYCLE_VISITED.load(Ordering::Relaxed);
    let lookup_calls = LOOKUP_ID_CALLS.load(Ordering::Relaxed);
    let view_calls = VIEW_OWNER_CALLS.load(Ordering::Relaxed);
    let view_scanned = VIEW_OWNER_OBJECTS_SCANNED.load(Ordering::Relaxed);
    ProfileSnapshot {
        flush_calls: FLUSH_CALLS.load(Ordering::Relaxed),
        flush_total_ms: ms(&FLUSH_TOTAL_NS),
        binding_evals,
        binding_js_ms: ms(&BINDING_EVAL_JS_NS),
        binding_cycle_ms: ms(&BINDING_CYCLE_NS),
        binding_cycle_visited_total: visited,
        binding_cycle_visited_per_eval: if binding_evals > 0 {
            visited as f64 / binding_evals as f64
        } else {
            0.0
        },
        dispatch_calls: DISPATCH_CALLS.load(Ordering::Relaxed),
        dispatch_ms: ms(&DISPATCH_NS),
        geometry_calls: GEOMETRY_CALLS.load(Ordering::Relaxed),
        geometry_ms: ms(&GEOMETRY_NS),
        container_calls: CONTAINER_CALLS.load(Ordering::Relaxed),
        container_ms: ms(&CONTAINER_NS),
        state_sync_calls: STATE_SYNC_CALLS.load(Ordering::Relaxed),
        state_sync_ms: ms(&STATE_SYNC_NS),
        handler_calls: HANDLER_CALLS.load(Ordering::Relaxed),
        handler_ms: ms(&HANDLER_NS),
        deferred_ms: ms(&DEFERRED_NS),
        destroy_calls: DESTROY_CALLS.load(Ordering::Relaxed),
        destroy_ms: ms(&DESTROY_NS),
        signals_dispatched: SIGNALS_DISPATCHED.load(Ordering::Relaxed),
        signals_queued: SIGNALS_QUEUED.load(Ordering::Relaxed),
        prop_changes: PROP_CHANGES.load(Ordering::Relaxed),
        lookup_id_calls: lookup_calls,
        lookup_id_ms: ms(&LOOKUP_ID_NS),
        lookup_id_parents_per_call: if lookup_calls > 0 { LOOKUP_ID_PARENTS_VISITED.load(Ordering::Relaxed) as f64 / lookup_calls as f64 } else { 0.0 },
        lookup_id_scope_chain_per_call: if lookup_calls > 0 { LOOKUP_ID_SCOPE_CHAIN_VISITED.load(Ordering::Relaxed) as f64 / lookup_calls as f64 } else { 0.0 },
        lookup_id_imports_ms: ms(&LOOKUP_ID_IMPORTS_NS),
        lookup_id_namespace_ms: ms(&LOOKUP_ID_NAMESPACE_NS),
        lookup_id_dynamic_common_ms: ms(&LOOKUP_ID_DYNAMIC_COMMON_NS),
        lookup_id_attached_ms: ms(&LOOKUP_ID_ATTACHED_NS),
        read_prop_calls: READ_PROP_CALLS.load(Ordering::Relaxed),
        read_prop_ms: ms(&READ_PROP_NS),
        view_owner_calls: view_calls,
        view_owner_objects_scanned_total: view_scanned,
        view_owner_objects_scanned_per_call: if view_calls > 0 { view_scanned as f64 / view_calls as f64 } else { 0.0 },
        view_owner_ms: ms(&VIEW_OWNER_NS),
        parse_program_calls: PARSE_PROGRAM_CALLS.load(Ordering::Relaxed),
        parse_program_ms: ms(&PARSE_PROGRAM_NS),
        parse_cache_hits: PARSE_CACHE_HITS.load(Ordering::Relaxed),
        interp_eval_expr_calls: INTERP_EVAL_EXPR_CALLS.load(Ordering::Relaxed),
    }
}

pub fn format_snapshot(s: &ProfileSnapshot) -> String {
    let base = format!(
        "flush_calls={} flush_total={:.1}ms binding_evals={} binding_js={:.1}ms binding_cycle={:.1}ms cycle_visited/eval={:.2} dispatch_calls={} dispatch={:.1}ms geometry_calls={} geometry={:.1}ms container_calls={} container={:.1}ms state_sync_calls={} state_sync={:.1}ms handler_calls={} handler={:.1}ms deferred={:.1}ms destroy_calls={} destroy={:.1}ms signals_dispatched={} signals_queued={} prop_changes={}",
        s.flush_calls,
        s.flush_total_ms,
        s.binding_evals,
        s.binding_js_ms,
        s.binding_cycle_ms,
        s.binding_cycle_visited_per_eval,
        s.dispatch_calls,
        s.dispatch_ms,
        s.geometry_calls,
        s.geometry_ms,
        s.container_calls,
        s.container_ms,
        s.state_sync_calls,
        s.state_sync_ms,
        s.handler_calls,
        s.handler_ms,
        s.deferred_ms,
        s.destroy_calls,
        s.destroy_ms,
        s.signals_dispatched,
        s.signals_queued,
        s.prop_changes
    );
    format!(
        "{base} lookup={}calls/{:.1}ms parents/call={:.2} scopechain/call={:.2} imports={:.1}ms namespace={:.1}ms dyncommon={:.1}ms attached={:.1}ms readprop={}calls/{:.1}ms viewowner={}calls scanned/call={:.1}({}) {:.1}ms parseprog={}calls/{:.1}ms cachehits={} evalexpr={}",
        s.lookup_id_calls, s.lookup_id_ms, s.lookup_id_parents_per_call, s.lookup_id_scope_chain_per_call,
        s.lookup_id_imports_ms, s.lookup_id_namespace_ms, s.lookup_id_dynamic_common_ms, s.lookup_id_attached_ms,
        s.read_prop_calls, s.read_prop_ms, s.view_owner_calls, s.view_owner_objects_scanned_per_call,
        s.view_owner_objects_scanned_total, s.view_owner_ms, s.parse_program_calls, s.parse_program_ms,
        s.parse_cache_hits, s.interp_eval_expr_calls
    )
}

/// Print a cumulative snapshot line (no-op unless enabled).
pub fn report_point(label: &str) {
    if enabled() {
        eprintln!("[kani-profile] {label} {}", format_snapshot(&snapshot()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshot_defaults_are_zero_without_profile() {
        // Counters only accumulate when KANI_PROFILE_BINDINGS is set in the
        // test process env before first use; in the normal test run they
        // stay zero and snapshot formatting must not panic.
        let snap = snapshot();
        let line = format_snapshot(&snap);
        assert!(line.contains("flush_calls="));
        assert!(line.contains("binding_evals="));
    }

    #[test]
    fn guard_is_noop_when_disabled() {
        let _guard = Guard::start(&FLUSH_TOTAL_NS);
        // Dropping must not panic regardless of enablement.
    }
}
