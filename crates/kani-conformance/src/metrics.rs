//! `/proc` metric parsing, A/B comparison and regression thresholds.
//!
//! All unit tests use synthetic fixture text; reading a live PID is only done
//! through [`read_live_pid`], which the CLI exposes behind an explicit
//! `--pid` argument and tests never call.

use std::fmt;
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

/// Schema version for metric snapshot JSON files.
pub const METRICS_SCHEMA_VERSION: u32 = 1;

/// Default `USER_HZ` assumed when converting CPU ticks to seconds.
pub const DEFAULT_CLK_TCK: u64 = 100;

/// Errors produced while parsing synthetic or live `/proc` text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MetricsError {
    MissingField(&'static str),
    InvalidValue { field: &'static str, value: String },
    Malformed(&'static str),
    EmptySamples,
    Io(String),
}

impl fmt::Display for MetricsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingField(field) => write!(f, "missing /proc field '{field}'"),
            Self::InvalidValue { field, value } => {
                write!(f, "invalid value for '{field}': '{value}'")
            }
            Self::Malformed(what) => write!(f, "malformed /proc input: {what}"),
            Self::EmptySamples => write!(f, "metric sample set is empty"),
            Self::Io(message) => write!(f, "I/O error while reading /proc metrics: {message}"),
        }
    }
}

impl std::error::Error for MetricsError {}

/// Process metrics extracted from `/proc/<pid>/{status,smaps_rollup,stat}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProcMetrics {
    pub pid: Option<u32>,
    pub rss_kb: u64,
    pub pss_kb: Option<u64>,
    pub hwm_kb: Option<u64>,
    pub threads: u64,
    pub cpu_user_ticks: u64,
    pub cpu_system_ticks: u64,
}

impl ProcMetrics {
    pub fn total_cpu_ticks(&self) -> u64 {
        self.cpu_user_ticks + self.cpu_system_ticks
    }

    /// CPU seconds using the given clock tick rate (`USER_HZ`).
    pub fn cpu_seconds(&self, hz: u64) -> f64 {
        let hz = if hz == 0 { DEFAULT_CLK_TCK } else { hz };
        self.total_cpu_ticks() as f64 / hz as f64
    }
}

/// Fields parsed from `/proc/<pid>/status`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusMetrics {
    pub pid: Option<u32>,
    pub rss_kb: u64,
    pub hwm_kb: Option<u64>,
    pub threads: u64,
}

/// Parse `/proc/<pid>/status`.
///
/// Required: `VmRSS` and `Threads`. Optional: `VmHWM` and `Pid`.
pub fn parse_status(text: &str) -> Result<StatusMetrics, MetricsError> {
    let mut pid = None;
    let mut rss_kb = None;
    let mut hwm_kb = None;
    let mut threads = None;

    for line in text.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let key = key.trim();
        let value = value.trim();
        match key {
            "Pid" => pid = Some(parse_u64("Pid", value)? as u32),
            "VmRSS" => rss_kb = Some(parse_kb("VmRSS", value)?),
            "VmHWM" => hwm_kb = Some(parse_kb("VmHWM", value)?),
            "Threads" => threads = Some(parse_u64("Threads", value)?),
            _ => {}
        }
    }

    Ok(StatusMetrics {
        pid,
        rss_kb: rss_kb.ok_or(MetricsError::MissingField("VmRSS"))?,
        hwm_kb,
        threads: threads.ok_or(MetricsError::MissingField("Threads"))?,
    })
}

/// Parse `Pss` (in kB) from `/proc/<pid>/smaps_rollup`.
pub fn parse_smaps_rollup_pss(text: &str) -> Result<u64, MetricsError> {
    for line in text.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        if key.trim() == "Pss" {
            return parse_kb("Pss", value.trim());
        }
    }
    Err(MetricsError::MissingField("Pss"))
}

/// CPU fields parsed from `/proc/<pid>/stat`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatMetrics {
    pub cpu_user_ticks: u64,
    pub cpu_system_ticks: u64,
    pub threads: u64,
}

/// Parse `utime`, `stime` and `num_threads` from `/proc/<pid>/stat`.
///
/// The second field (`comm`) may contain spaces and parentheses, so parsing
/// starts after the last `)`.
pub fn parse_stat(text: &str) -> Result<StatMetrics, MetricsError> {
    let open = text
        .find('(')
        .ok_or(MetricsError::Malformed("stat is missing '('"))?;
    let close = text
        .rfind(')')
        .ok_or(MetricsError::Malformed("stat is missing ')'"))?;
    if close < open {
        return Err(MetricsError::Malformed("stat parentheses are reversed"));
    }
    let tail = &text[close + 1..];
    let fields: Vec<&str> = tail.split_whitespace().collect();
    // Field 3 (state) is index 0 in tail; utime=14 -> 11, stime=15 -> 12,
    // num_threads=20 -> 17.
    if fields.len() < 18 {
        return Err(MetricsError::Malformed(
            "stat has fewer fields than expected",
        ));
    }
    let cpu_user_ticks = parse_u64("utime", fields[11])?;
    let cpu_system_ticks = parse_u64("stime", fields[12])?;
    let threads = parse_u64("num_threads", fields[17])?;
    Ok(StatMetrics {
        cpu_user_ticks,
        cpu_system_ticks,
        threads,
    })
}

/// Combine synthetic `/proc` sections into one [`ProcMetrics`].
///
/// `smaps_rollup` and `stat` are optional; when `stat` is absent CPU ticks are
/// reported as zero and only status data is available.
pub fn parse_proc_sections(
    status: &str,
    smaps_rollup: Option<&str>,
    stat: Option<&str>,
) -> Result<ProcMetrics, MetricsError> {
    let status = parse_status(status)?;
    let pss_kb = match smaps_rollup {
        Some(text) => Some(parse_smaps_rollup_pss(text)?),
        None => None,
    };
    let (cpu_user_ticks, cpu_system_ticks, threads) = match stat {
        Some(text) => {
            let stat = parse_stat(text)?;
            (
                stat.cpu_user_ticks,
                stat.cpu_system_ticks,
                status.threads.max(stat.threads),
            )
        }
        None => (0, 0, status.threads),
    };
    Ok(ProcMetrics {
        pid: status.pid,
        rss_kb: status.rss_kb,
        pss_kb,
        hwm_kb: status.hwm_kb,
        threads,
        cpu_user_ticks,
        cpu_system_ticks,
    })
}

/// Read live metrics for an explicit PID from `/proc`.
///
/// Never call this from tests or default code paths; the CLI requires an
/// explicit `--pid` argument to reach it.
pub fn read_live_pid(pid: u32) -> Result<ProcMetrics, MetricsError> {
    let base = Path::new("/proc").join(pid.to_string());
    let status = fs::read_to_string(base.join("status"))
        .map_err(|error| MetricsError::Io(format!("{}: {error}", base.join("status").display())))?;
    let smaps_path = base.join("smaps_rollup");
    let smaps = if smaps_path.is_file() {
        Some(
            fs::read_to_string(&smaps_path)
                .map_err(|error| MetricsError::Io(format!("{}: {error}", smaps_path.display())))?,
        )
    } else {
        None
    };
    let stat_path = base.join("stat");
    let stat = fs::read_to_string(&stat_path)
        .map_err(|error| MetricsError::Io(format!("{}: {error}", stat_path.display())))?;
    parse_proc_sections(&status, smaps.as_deref(), Some(&stat))
}

/// One A/B sample: process metrics plus optional VRAM measured externally.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MetricSample {
    pub proc: ProcMetrics,
    /// VRAM bytes (for example from `kani-render` `RenderStats` in the future).
    #[serde(default)]
    pub vram_bytes: Option<u64>,
}

/// Serializable collection of samples used by the CLI and soak runs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MetricSnapshotFile {
    pub schema_version: u32,
    pub samples: Vec<MetricSample>,
}

impl MetricSnapshotFile {
    pub fn new(samples: Vec<MetricSample>) -> Self {
        Self {
            schema_version: METRICS_SCHEMA_VERSION,
            samples,
        }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("metrics snapshot is serializable")
    }

    pub fn from_json(input: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(input)
    }
}

/// Aggregated statistics used to compare A and B.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SampleSummary {
    pub samples: usize,
    pub rss_kb_median: f64,
    pub pss_kb_median: Option<f64>,
    pub hwm_kb_max: Option<f64>,
    pub threads_max: u64,
    pub cpu_seconds_median: f64,
    pub vram_bytes_max: Option<f64>,
}

/// Aggregate a non-empty sample list into robust summary metrics.
pub fn summarize_samples(samples: &[MetricSample], hz: u64) -> Result<SampleSummary, MetricsError> {
    if samples.is_empty() {
        return Err(MetricsError::EmptySamples);
    }
    let rss: Vec<f64> = samples.iter().map(|s| s.proc.rss_kb as f64).collect();
    let pss: Vec<f64> = samples
        .iter()
        .filter_map(|s| s.proc.pss_kb.map(|value| value as f64))
        .collect();
    let hwm: Vec<f64> = samples
        .iter()
        .filter_map(|s| s.proc.hwm_kb.map(|value| value as f64))
        .collect();
    let cpu: Vec<f64> = samples
        .iter()
        .map(|s| s.proc.cpu_seconds(hz))
        .collect();
    let vram: Vec<f64> = samples
        .iter()
        .filter_map(|s| s.vram_bytes.map(|value| value as f64))
        .collect();
    Ok(SampleSummary {
        samples: samples.len(),
        rss_kb_median: median(&rss),
        pss_kb_median: (!pss.is_empty()).then(|| median(&pss)),
        hwm_kb_max: hwm.iter().copied().reduce(f64::max),
        threads_max: samples.iter().map(|s| s.proc.threads).max().unwrap_or(0),
        cpu_seconds_median: median(&cpu),
        vram_bytes_max: vram.iter().copied().reduce(f64::max),
    })
}

fn median(values: &[f64]) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let mut sorted = values.to_vec();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let middle = sorted.len() / 2;
    if sorted.len() % 2 == 0 {
        (sorted[middle - 1] + sorted[middle]) / 2.0
    } else {
        sorted[middle]
    }
}

/// Regression thresholds expressed as maximum allowed percentage increase.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RegressionThresholds {
    /// Default contract threshold: RSS > +5% is a regression.
    pub max_rss_increase_pct: f64,
    pub max_pss_increase_pct: f64,
    pub max_hwm_increase_pct: f64,
    pub max_vram_increase_pct: f64,
    pub max_threads_increase_pct: f64,
    pub max_cpu_increase_pct: f64,
}

impl Default for RegressionThresholds {
    fn default() -> Self {
        Self {
            max_rss_increase_pct: 5.0,
            max_pss_increase_pct: 5.0,
            max_hwm_increase_pct: 5.0,
            max_vram_increase_pct: 5.0,
            max_threads_increase_pct: 5.0,
            max_cpu_increase_pct: 5.0,
        }
    }
}

/// One metric comparison between baseline (A) and candidate (B).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RegressionCheck {
    pub metric: String,
    pub baseline: f64,
    pub candidate: f64,
    /// Percentage change; `None` when baseline was zero and candidate > 0.
    pub delta_percent: Option<f64>,
    pub threshold_percent: f64,
    pub regressed: bool,
}

/// A/B comparison result over all available metrics.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AbReport {
    pub baseline: SampleSummary,
    pub candidate: SampleSummary,
    pub checks: Vec<RegressionCheck>,
}

impl AbReport {
    pub fn regressed(&self) -> bool {
        self.checks.iter().any(|check| check.regressed)
    }

    pub fn regressions(&self) -> Vec<&RegressionCheck> {
        self.checks.iter().filter(|check| check.regressed).collect()
    }

    pub fn render_summary(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!(
            "A/B metrics: {} baseline sample(s), {} candidate sample(s) — {}\n",
            self.baseline.samples,
            self.candidate.samples,
            if self.regressed() {
                "REGRESSION"
            } else {
                "ok"
            }
        ));
        for check in &self.checks {
            let delta = check
                .delta_percent
                .map(|percent| format!("{percent:+.2}%"))
                .unwrap_or_else(|| "n/a".to_string());
            out.push_str(&format!(
                "  {:<8} {:.1} -> {:.1} ({delta}, limit +{:.1}%) {}\n",
                check.metric,
                check.baseline,
                check.candidate,
                check.threshold_percent,
                if check.regressed { "REGRESSED" } else { "ok" }
            ));
        }
        out
    }
}

/// Compare baseline (A) and candidate (B) sample sets.
pub fn compare_ab(
    baseline: &[MetricSample],
    candidate: &[MetricSample],
    thresholds: &RegressionThresholds,
    hz: u64,
) -> Result<AbReport, MetricsError> {
    let baseline_summary = summarize_samples(baseline, hz)?;
    let candidate_summary = summarize_samples(candidate, hz)?;
    let mut checks = Vec::new();

    checks.push(pct_check(
        "rss",
        baseline_summary.rss_kb_median,
        candidate_summary.rss_kb_median,
        thresholds.max_rss_increase_pct,
    ));
    if let (Some(base), Some(cand)) = (
        baseline_summary.pss_kb_median,
        candidate_summary.pss_kb_median,
    ) {
        checks.push(pct_check("pss", base, cand, thresholds.max_pss_increase_pct));
    }
    if let (Some(base), Some(cand)) = (baseline_summary.hwm_kb_max, candidate_summary.hwm_kb_max)
    {
        checks.push(pct_check("hwm", base, cand, thresholds.max_hwm_increase_pct));
    }
    if let (Some(base), Some(cand)) = (baseline_summary.vram_bytes_max, candidate_summary.vram_bytes_max) {
        checks.push(pct_check("vram", base, cand, thresholds.max_vram_increase_pct));
    }
    checks.push(pct_check(
        "threads",
        baseline_summary.threads_max as f64,
        candidate_summary.threads_max as f64,
        thresholds.max_threads_increase_pct,
    ));
    checks.push(pct_check(
        "cpu",
        baseline_summary.cpu_seconds_median,
        candidate_summary.cpu_seconds_median,
        thresholds.max_cpu_increase_pct,
    ));

    Ok(AbReport {
        baseline: baseline_summary,
        candidate: candidate_summary,
        checks,
    })
}

fn pct_check(metric: &str, baseline: f64, candidate: f64, threshold_percent: f64) -> RegressionCheck {
    let (delta_percent, regressed) = if baseline > 0.0 {
        let delta = (candidate - baseline) / baseline * 100.0;
        (Some(delta), delta > threshold_percent)
    } else if candidate > baseline {
        (None, true)
    } else {
        (Some(0.0), false)
    };
    RegressionCheck {
        metric: metric.to_string(),
        baseline,
        candidate,
        delta_percent,
        threshold_percent,
        regressed,
    }
}

fn parse_u64(field: &'static str, raw: &str) -> Result<u64, MetricsError> {
    raw.split_whitespace()
        .next()
        .ok_or_else(|| MetricsError::InvalidValue {
            field,
            value: raw.to_string(),
        })?
        .parse::<u64>()
        .map_err(|_| MetricsError::InvalidValue {
            field,
            value: raw.to_string(),
        })
}

fn parse_kb(field: &'static str, raw: &str) -> Result<u64, MetricsError> {
    let mut parts = raw.split_whitespace();
    let number = parts.next().ok_or_else(|| MetricsError::InvalidValue {
        field,
        value: raw.to_string(),
    })?;
    let value = number.parse::<u64>().map_err(|_| MetricsError::InvalidValue {
        field,
        value: raw.to_string(),
    })?;
    if let Some(unit) = parts.next() {
        if unit != "kB" {
            return Err(MetricsError::InvalidValue {
                field,
                value: raw.to_string(),
            });
        }
    }
    Ok(value)
}
