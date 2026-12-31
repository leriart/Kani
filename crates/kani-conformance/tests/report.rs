use kani_conformance::metrics::{
    MetricSample, ProcMetrics, RegressionThresholds, compare_ab,
};
use kani_conformance::report::{
    CheckStatus, ConformanceCheck, ConformanceReport, REPORT_SCHEMA_VERSION, SoakReport,
};

fn metric_sample(rss_kb: u64, cpu_ticks: u64) -> MetricSample {
    MetricSample {
        proc: ProcMetrics {
            pid: Some(1),
            rss_kb,
            pss_kb: Some(rss_kb / 2),
            hwm_kb: Some(rss_kb),
            threads: 4,
            cpu_user_ticks: cpu_ticks,
            cpu_system_ticks: 0,
        },
        vram_bytes: Some(1024),
    }
}

#[test]
fn report_aggregates_check_statuses_and_markdown() {
    let mut report = ConformanceReport::new("Kani conformance");
    report.push(ConformanceCheck::pass("parse", "213 QML files"));
    report.push(ConformanceCheck::skip("kabuto", "corpus not configured"));
    report.push(ConformanceCheck::fail("oracle", "1 difference"));
    assert_eq!(report.schema_version, REPORT_SCHEMA_VERSION);
    assert_eq!(report.count(CheckStatus::Pass), 1);
    assert_eq!(report.count(CheckStatus::Skip), 1);
    assert_eq!(report.count(CheckStatus::Fail), 1);
    assert_eq!(report.status(), CheckStatus::Fail);

    let markdown = report.render_markdown();
    assert!(markdown.contains("# Kani conformance"));
    assert!(markdown.contains("Overall status: **fail**"));
    assert!(markdown.contains("| `parse` | pass |"));
    assert!(markdown.contains("| `oracle` | fail |"));
}

#[test]
fn report_fails_on_metric_regression_even_when_checks_pass() {
    let mut report = ConformanceReport::new("metrics");
    report.push(ConformanceCheck::pass("smoke", "ok"));
    let ab = compare_ab(
        &[metric_sample(100_000, 100)],
        &[metric_sample(120_000, 100)],
        &RegressionThresholds::default(),
        100,
    )
    .unwrap();
    assert_eq!(report.status(), CheckStatus::Pass);
    report.metrics = Some(ab);
    assert_eq!(report.status(), CheckStatus::Fail);
    let markdown = report.render_markdown();
    assert!(markdown.contains("## A/B metrics"));
    assert!(markdown.contains("REGRESSION"));
}

#[test]
fn soak_skeleton_serializes_and_renders() {
    let mut report = ConformanceReport::new("soak");
    report.push(ConformanceCheck::pass("soak-setup", "synthetic"));
    report.soak = Some(SoakReport {
        duration_seconds: 30,
        sample_interval_seconds: 5,
        iterations: 6,
        warmup_iterations: 1,
        metrics: None,
        notes: vec!["synthetic soak report skeleton".to_string()],
    });
    let json = report.to_json();
    let parsed = ConformanceReport::from_json(&json).expect("report JSON round-trip");
    assert_eq!(report, parsed);
    let markdown = report.render_markdown();
    assert!(markdown.contains("## Soak"));
    assert!(markdown.contains("Duration: 30 s"));
    assert!(markdown.contains("synthetic soak report skeleton"));
    assert_eq!(report.status(), CheckStatus::Pass);
}

#[test]
fn empty_report_has_skip_status() {
    let report = ConformanceReport::new("empty");
    assert_eq!(report.status(), CheckStatus::Skip);
    assert!(report.render_markdown().contains("Overall status: **skip**"));
}
