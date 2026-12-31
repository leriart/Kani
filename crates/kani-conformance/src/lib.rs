//! Conformance tooling for the pure-Rust Kani engine.
//!
//! The crate provides:
//!
//! - [`corpus`]: deterministic QML file discovery and parse reporting.
//! - [`inventory`]: reproducible API inventory of a QML corpus (imports, base
//!   types, properties, signals, functions, handlers, enums, inline
//!   components) with JSON and Markdown renderers.
//!
//! - [`smoke`]: lenient headless loading of real Kani/Kabuto QML.
//! - [`oracle`]: differential Qt-vs-Rust snapshot trait and JSON format.
//! - [`scene`]: scene/screenshot manifest model for future visual tests.
//! - [`metrics`]: `/proc` metrics parser, A/B comparison and regression
//!   thresholds.
//! - [`report`]: soak/conformance report skeleton.
//! - [`soak`]: deterministic headless stability/leak/soak suite across the
//!   QML runtime, Quickshell runtime, IPC registry, session and WM layers.
//! - [`startup`]: deterministic parse/load determinism checks (iteration-count
//!   based, no wall-clock assertions).
//! - [`audit`]: pure-Rust Qt-free workspace/lockfile/binary audit mirroring
//!   `scripts/check-no-qt.sh`.
//!
//! All modules follow the same rules: pure Rust, no Qt, no display, no
//! session access. Apart from the soak RSS helper (which only reads
//! `/proc/self/status`), live `/proc` reads only happen through the explicit
//! CLI `--pid` path, never in tests.

pub mod audit;
pub mod corpus;
pub mod inventory;
pub mod metrics;
pub mod oracle;
pub mod report;
pub mod scene;
pub mod smoke;
pub mod soak;
pub mod startup;

pub use corpus::{
    CorpusFile, CorpusRoot, ParseFailure, ParseReport, collect_qml_files, kabuto_root,
    locate_kabuto_root, parse_corpus,
};
pub use inventory::{ApiInventory, Counts, INVENTORY_SCHEMA_VERSION, scan_root};
pub use metrics::{
    AbReport, MetricSample, MetricSnapshotFile, ProcMetrics, RegressionThresholds, compare_ab,
    parse_proc_sections, parse_smaps_rollup_pss, parse_stat, parse_status, summarize_samples,
};
pub use oracle::{
    OracleCase, OracleDiff, OracleDiffConfig, OracleSnapshot, RuntimeOracle, RustRuntimeOracle,
};
pub use audit::{
    AuditCheck, AuditReport, audit_binary, audit_manifests, audit_workspace, inspect_ldd_output,
    scan_lockfile_text, scan_manifest_text,
};
pub use report::{CheckStatus, ConformanceCheck, ConformanceReport, SoakReport};
pub use scene::{CapturedFrame, SceneManifest, SceneScenario};
pub use smoke::{SmokeSummary, load_lenient_file, load_lenient_str};
pub use soak::{
    EngineCounts, SoakConfig, SoakOutcome, engine_counts, parse_vm_hwm_kb, parse_vm_rss_kb,
    read_self_rss_kb, rss_growth_allowance_kb, run_soak,
};
pub use startup::{DeterminismReport, StartupSample, check_file_determinism, check_str_determinism};
