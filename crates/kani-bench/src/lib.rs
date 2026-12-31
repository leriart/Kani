// SPDX-License-Identifier: AGPL-3.0-only
//! Reproducible headless benchmark harness for the pure-Rust Kani runtime.
//!
//! The harness collects:
//!
//! - QML corpus read+parse throughput (`parse`),
//! - cold vs warm QML startup with the persistent `qml-runtime` AST cache
//!   (`startup`),
//! - async `Loader` time-slicing vs synchronous loading (`async_loader`),
//! - headless wgpu offscreen rendering metrics (`render`),
//! - renderer cache stress, tight cache bounds and reclaim (`memory`),
//! - binary/bundle/source footprint (`footprint`).
//!
//! Every measurement reports deterministic counts and a stable JSON schema.
//! Tests use tiny iteration counts and assert counts/validity instead of
//! wall-clock thresholds; missing Kabuto checkouts and wgpu adapters skip
//! cleanly.

pub mod async_bench;
pub mod env;
pub mod footprint;
pub mod memory;
pub mod parse;
pub mod render;
pub mod report;
pub mod startup;

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub use async_bench::{
    AsyncCase, AsyncPauseResume, AsyncSection, run_async,
};
pub use env::{
    AdapterInfoReport, Environment, default_kabuto_root, default_kani_root,
};
pub use footprint::{
    BinaryFootprint, DOCUMENTED_QT_BUNDLE_BYTES, FootprintSection, QtBundleReference,
    SourceFootprint, run_footprint,
};
pub use memory::{
    CacheLimitsReport, MemoryBoundsReport, MemorySection, MemorySnapshot, MemoryStressReport,
    run_memory,
};
pub use parse::{
    CorpusParseReport, KABUTO_SKIPPED_DIRS, ParseSection, run_parse,
};
pub use render::{
    RenderCacheReport, RenderSection, RenderStatsReport, run_render,
};
pub use startup::{
    CacheStatsReport, StartupFixture, StartupSection, StartupVariant, run_startup,
};

/// Version of the JSON report schema.
pub const REPORT_SCHEMA_VERSION: u32 = 1;
/// Stable tool identifier in JSON reports.
pub const TOOL_NAME: &str = "kani-bench";

/// Which benchmark sections to execute.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BenchCommand {
    All,
    Parse,
    Startup,
    Async,
    Render,
    Memory,
    Footprint,
}

/// Benchmark configuration. All paths are explicit; the harness only writes
/// temporary files below the OS temporary directory and removes them.
#[derive(Debug, Clone)]
pub struct BenchConfig {
    pub quick: bool,
    pub runs: usize,
    pub frames: usize,
    pub kani_root: PathBuf,
    pub kabuto_root: Option<PathBuf>,
    pub include_shell: bool,
    pub binary: Option<PathBuf>,
    pub qt_bundle: Option<PathBuf>,
    pub render_width: u32,
    pub render_height: u32,
    pub async_children: usize,
    pub async_budgets: Vec<usize>,
}

impl BenchConfig {
    /// Full-mode defaults for the Kani workspace.
    pub fn workspace(kani_root: impl Into<PathBuf>, kabuto_root: Option<PathBuf>) -> Self {
        Self {
            quick: false,
            runs: 3,
            frames: 30,
            kani_root: kani_root.into(),
            kabuto_root,
            include_shell: true,
            binary: None,
            qt_bundle: None,
            render_width: 1280,
            render_height: 720,
            async_children: 64,
            async_budgets: vec![1, 4, 16],
        }
    }

    /// Apply quick-mode defaults (fast single-run measurements).
    pub fn apply_quick(&mut self) {
        self.quick = true;
        self.runs = 1;
        self.frames = 8;
        self.include_shell = false;
        self.async_children = 24;
        self.async_budgets = vec![1, 8];
    }

    /// Small deterministic configuration for unit/integration tests.
    pub fn test_quick(kani_root: impl Into<PathBuf>, kabuto_root: Option<PathBuf>) -> Self {
        let mut config = Self::workspace(kani_root, kabuto_root);
        config.apply_quick();
        config.render_width = 128;
        config.render_height = 72;
        config.frames = 2;
        config.async_children = 12;
        config.async_budgets = vec![1, 4];
        config
    }
}

/// Top-level benchmark report with stable JSON field names and section order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BenchReport {
    pub schema_version: u32,
    pub tool: String,
    pub tool_version: String,
    pub mode: String,
    pub runs: usize,
    pub frames: usize,
    pub environment: Environment,
    pub parse: Option<ParseSection>,
    pub startup: Option<StartupSection>,
    pub async_loader: Option<AsyncSection>,
    pub render: Option<RenderSection>,
    pub memory: Option<MemorySection>,
    pub footprint: Option<FootprintSection>,
}

impl BenchReport {
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("benchmark report is serializable")
    }

    pub fn from_json(input: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(input)
    }

    pub fn render_human(&self) -> String {
        report::render_human(self)
    }
}

impl Default for BenchConfig {
    fn default() -> Self {
        Self::workspace(default_kani_root(), default_kabuto_root())
    }
}

/// Execute the selected benchmark command and return a report.
pub fn run_report(config: &BenchConfig, command: BenchCommand) -> Result<BenchReport, String> {
    if config.runs == 0 {
        return Err("--runs expects a positive integer".to_string());
    }
    if config.frames == 0 {
        return Err("--frames expects a positive integer".to_string());
    }
    let all = matches!(command, BenchCommand::All);
    let mut report = BenchReport {
        schema_version: REPORT_SCHEMA_VERSION,
        tool: TOOL_NAME.to_string(),
        tool_version: env!("CARGO_PKG_VERSION").to_string(),
        mode: if config.quick {
            "quick".to_string()
        } else {
            "full".to_string()
        },
        runs: config.runs,
        frames: config.frames,
        environment: Environment::detect(),
        parse: None,
        startup: None,
        async_loader: None,
        render: None,
        memory: None,
        footprint: None,
    };

    if all || matches!(command, BenchCommand::Parse) {
        report.parse = Some(run_parse(
            &config.kani_root,
            config.kabuto_root.as_deref(),
            config.runs,
        )?);
    }
    if all || matches!(command, BenchCommand::Startup) {
        report.startup = Some(run_startup(
            config.kabuto_root.as_deref(),
            config.runs,
            config.include_shell,
            config.quick,
        )?);
    }
    if all || matches!(command, BenchCommand::Async) {
        report.async_loader = Some(run_async(
            config.async_children,
            &config.async_budgets,
            config.runs,
        )?);
    }
    if all || matches!(command, BenchCommand::Render) {
        let section = run_render(
            config.render_width,
            config.render_height,
            config.frames,
            config.runs,
        )?;
        if let Some(adapter) = &section.adapter {
            report.environment.adapter = Some(adapter.clone());
        }
        report.render = Some(section);
    }
    if all || matches!(command, BenchCommand::Memory) {
        let section = run_memory(
            config.render_width,
            config.render_height,
            config.quick,
        )?;
        if report.environment.adapter.is_none() {
            if let Some(adapter) = &section.adapter {
                report.environment.adapter = Some(adapter.clone());
            }
        }
        report.memory = Some(section);
    }
    if all || matches!(command, BenchCommand::Footprint) {
        report.footprint = Some(run_footprint(
            &config.kani_root,
            config.binary.as_deref(),
            config.qt_bundle.as_deref(),
        )?);
    }
    Ok(report)
}

/// Convenience helper used by tests and callers with explicit paths.
pub fn run_selected(
    config: &BenchConfig,
    command: BenchCommand,
) -> Result<BenchReport, String> {
    run_report(config, command)
}

/// Returns true when the path looks like a workspace root with crates.
pub fn is_workspace_root(path: &Path) -> bool {
    path.join("Cargo.toml").is_file() && path.join("crates").is_dir()
}
