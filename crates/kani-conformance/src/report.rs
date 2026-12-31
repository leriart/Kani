//! Conformance and soak report skeleton.
//!
//! The report is plain data: tests build it from synthetic checks and metrics,
//! and it serializes to deterministic JSON or Markdown.

use serde::{Deserialize, Serialize};

use crate::metrics::AbReport;

/// Report schema version.
pub const REPORT_SCHEMA_VERSION: u32 = 1;

/// Outcome of one conformance check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CheckStatus {
    Pass,
    Fail,
    Skip,
}

impl CheckStatus {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Pass => "pass",
            Self::Fail => "fail",
            Self::Skip => "skip",
        }
    }
}

/// One named check inside a conformance report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConformanceCheck {
    pub id: String,
    pub status: CheckStatus,
    pub detail: String,
}

impl ConformanceCheck {
    pub fn pass(id: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            status: CheckStatus::Pass,
            detail: detail.into(),
        }
    }

    pub fn fail(id: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            status: CheckStatus::Fail,
            detail: detail.into(),
        }
    }

    pub fn skip(id: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            status: CheckStatus::Skip,
            detail: detail.into(),
        }
    }
}

/// Soak-run parameters and result summary.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SoakReport {
    pub duration_seconds: u64,
    pub sample_interval_seconds: u64,
    pub iterations: u64,
    pub warmup_iterations: u64,
    pub metrics: Option<AbReport>,
    pub notes: Vec<String>,
}

impl SoakReport {
    pub fn skeleton(duration_seconds: u64, sample_interval_seconds: u64) -> Self {
        Self {
            duration_seconds,
            sample_interval_seconds,
            iterations: 0,
            warmup_iterations: 0,
            metrics: None,
            notes: Vec::new(),
        }
    }
}

/// Top-level conformance report.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ConformanceReport {
    pub schema_version: u32,
    pub title: String,
    pub checks: Vec<ConformanceCheck>,
    pub metrics: Option<AbReport>,
    pub soak: Option<SoakReport>,
}

impl ConformanceReport {
    pub fn new(title: impl Into<String>) -> Self {
        Self {
            schema_version: REPORT_SCHEMA_VERSION,
            title: title.into(),
            checks: Vec::new(),
            metrics: None,
            soak: None,
        }
    }

    pub fn push(&mut self, check: ConformanceCheck) {
        self.checks.push(check);
    }

    pub fn count(&self, status: CheckStatus) -> usize {
        self.checks
            .iter()
            .filter(|check| check.status == status)
            .count()
    }

    /// Overall status: a failed check or a metric regression fails the report.
    pub fn status(&self) -> CheckStatus {
        let metric_regressed = self
            .metrics
            .as_ref()
            .is_some_and(|metrics| metrics.regressed())
            || self
                .soak
                .as_ref()
                .and_then(|soak| soak.metrics.as_ref())
                .is_some_and(|metrics| metrics.regressed());
        if self.count(CheckStatus::Fail) > 0 || metric_regressed {
            CheckStatus::Fail
        } else if self.checks.is_empty() {
            CheckStatus::Skip
        } else {
            CheckStatus::Pass
        }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("report is serializable")
    }

    pub fn from_json(input: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(input)
    }

    pub fn render_markdown(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!("# {}\n\n", self.title));
        out.push_str(&format!("Overall status: **{}**\n\n", self.status().as_str()));
        out.push_str(&format!(
            "Checks: {} passed, {} failed, {} skipped.\n\n",
            self.count(CheckStatus::Pass),
            self.count(CheckStatus::Fail),
            self.count(CheckStatus::Skip)
        ));
        if !self.checks.is_empty() {
            out.push_str("| Check | Status | Detail |\n|---|---|---|\n");
            for check in &self.checks {
                out.push_str(&format!(
                    "| `{}` | {} | {} |\n",
                    check.id,
                    check.status.as_str(),
                    check.detail.replace('|', "\\|")
                ));
            }
            out.push('\n');
        }
        if let Some(metrics) = &self.metrics {
            out.push_str("## A/B metrics\n\n```\n");
            out.push_str(&metrics.render_summary());
            out.push_str("```\n\n");
        }
        if let Some(soak) = &self.soak {
            out.push_str("## Soak\n\n");
            out.push_str(&format!(
                "- Duration: {} s (every {} s)\n- Iterations: {} (warmup {})\n",
                soak.duration_seconds,
                soak.sample_interval_seconds,
                soak.iterations,
                soak.warmup_iterations
            ));
            for note in &soak.notes {
                out.push_str(&format!("- Note: {note}\n"));
            }
            out.push('\n');
        }
        out
    }
}
