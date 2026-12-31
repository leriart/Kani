use kani_conformance::metrics::{
    DEFAULT_CLK_TCK, MetricSample, MetricSnapshotFile, MetricsError, ProcMetrics,
    RegressionThresholds, compare_ab, parse_proc_sections, parse_smaps_rollup_pss, parse_stat,
    parse_status, summarize_samples,
};

const STATUS: &str = "\
Name:\tkani
State:\tS (sleeping)
Pid:\t4242
Threads:\t12
VmPeak:\t  900000 kB
VmHWM:\t  200000 kB
VmRSS:\t  150000 kB
";

const SMAPS_ROLLUP: &str = "\
00400000-7ffc00000000 ---p 00000000 00:00 0                          [rollup]
Rss:                150000 kB
Pss:                120000 kB
Pss_Anon:            90000 kB
";

// Field layout: pid (comm) state ppid ... utime=14 stime=15 ... num_threads=20.
const STAT: &str = "4242 (kani worker (render)) S 1 4242 4242 0 -1 4194304 123 0 0 0 250 50 0 0 20 0 12 0 1000 123456 789 0 0";

fn sample(rss_kb: u64, pss_kb: Option<u64>, hwm_kb: Option<u64>, threads: u64, user_ticks: u64, system_ticks: u64) -> MetricSample {
    MetricSample {
        proc: ProcMetrics {
            pid: Some(9999),
            rss_kb,
            pss_kb,
            hwm_kb,
            threads,
            cpu_user_ticks: user_ticks,
            cpu_system_ticks: system_ticks,
        },
        vram_bytes: None,
    }
}

#[test]
fn parses_synthetic_proc_sections() {
    let status = parse_status(STATUS).unwrap();
    assert_eq!(status.pid, Some(4242));
    assert_eq!(status.rss_kb, 150_000);
    assert_eq!(status.hwm_kb, Some(200_000));
    assert_eq!(status.threads, 12);

    assert_eq!(parse_smaps_rollup_pss(SMAPS_ROLLUP).unwrap(), 120_000);

    let stat = parse_stat(STAT).unwrap();
    assert_eq!(stat.cpu_user_ticks, 250);
    assert_eq!(stat.cpu_system_ticks, 50);
    assert_eq!(stat.threads, 12);

    let proc = parse_proc_sections(STATUS, Some(SMAPS_ROLLUP), Some(STAT)).unwrap();
    assert_eq!(proc.pid, Some(4242));
    assert_eq!(proc.rss_kb, 150_000);
    assert_eq!(proc.pss_kb, Some(120_000));
    assert_eq!(proc.hwm_kb, Some(200_000));
    assert_eq!(proc.threads, 12);
    assert_eq!(proc.total_cpu_ticks(), 300);
    assert!((proc.cpu_seconds(DEFAULT_CLK_TCK) - 3.0).abs() < 1e-9);
}

#[test]
fn optional_sections_are_handled() {
    let proc = parse_proc_sections(STATUS, None, None).unwrap();
    assert_eq!(proc.pss_kb, None);
    assert_eq!(proc.cpu_user_ticks, 0);
    assert_eq!(proc.threads, 12);
}

#[test]
fn malformed_proc_text_reports_errors() {
    assert_eq!(
        parse_status("Name:\tkani\n"),
        Err(MetricsError::MissingField("VmRSS"))
    );
    assert_eq!(
        parse_status("VmRSS:\tnot-a-number kB\nThreads:\t1\n"),
        Err(MetricsError::InvalidValue {
            field: "VmRSS",
            value: "not-a-number kB".to_string(),
        })
    );
    assert_eq!(
        parse_status("VmRSS:\t10 kB\n"),
        Err(MetricsError::MissingField("Threads"))
    );
    assert_eq!(
        parse_smaps_rollup_pss("Rss: 10 kB\n"),
        Err(MetricsError::MissingField("Pss"))
    );
    assert_eq!(
        parse_stat("4242 (kani) S 1"),
        Err(MetricsError::Malformed(
            "stat has fewer fields than expected"
        ))
    );
    assert!(parse_stat("no parentheses").is_err());
}

#[test]
fn summary_uses_median_for_rss_and_cpu_and_max_for_hwm_threads() {
    let samples = vec![
        sample(100, Some(80), Some(120), 4, 100, 20),
        sample(120, Some(90), Some(130), 6, 110, 10),
        sample(1_000, Some(900), Some(2_000), 5, 900, 100),
    ];
    let summary = summarize_samples(&samples, 100).unwrap();
    assert_eq!(summary.samples, 3);
    assert_eq!(summary.rss_kb_median, 120.0);
    assert_eq!(summary.pss_kb_median, Some(90.0));
    assert_eq!(summary.hwm_kb_max, Some(2_000.0));
    assert_eq!(summary.threads_max, 6);
    assert_eq!(summary.cpu_seconds_median, 1.2);
    assert_eq!(summarize_samples(&[], 100), Err(MetricsError::EmptySamples));
}

#[test]
fn ab_compare_passes_within_thresholds() {
    let baseline = vec![sample(100_000, Some(80_000), Some(120_000), 10, 500, 100)];
    let candidate = vec![sample(104_000, Some(82_000), Some(124_000), 10, 510, 100)];
    let report = compare_ab(&baseline, &candidate, &RegressionThresholds::default(), 100).unwrap();
    assert!(!report.regressed(), "{}", report.render_summary());
    assert!(report.regressions().is_empty());
}

#[test]
fn ab_compare_detects_rss_and_cpu_regressions() {
    let baseline = vec![sample(100_000, Some(80_000), Some(120_000), 10, 500, 100)];
    let candidate = vec![sample(106_000, Some(80_000), Some(120_000), 10, 650, 100)];
    let report = compare_ab(&baseline, &candidate, &RegressionThresholds::default(), 100).unwrap();
    assert!(report.regressed());
    let regressions = report.regressions();
    assert!(regressions.iter().any(|check| check.metric == "rss"));
    assert!(regressions.iter().any(|check| check.metric == "cpu"));
    let rss = report.checks.iter().find(|check| check.metric == "rss").unwrap();
    assert!((rss.delta_percent.unwrap() - 6.0).abs() < 1e-6);
    assert!(report.render_summary().contains("REGRESSION"));
}

#[test]
fn custom_thresholds_and_zero_baseline_are_respected() {
    let baseline = vec![sample(100_000, None, None, 10, 0, 0)];
    let candidate = vec![sample(110_000, None, None, 10, 0, 0)];
    let mut thresholds = RegressionThresholds::default();
    thresholds.max_rss_increase_pct = 15.0;
    let report = compare_ab(&baseline, &candidate, &thresholds, 100).unwrap();
    assert!(!report.regressed());

    let zero_base = vec![sample(100_000, None, None, 0, 0, 0)];
    let zero_cand = vec![sample(100_000, None, None, 1, 0, 0)];
    let report = compare_ab(&zero_base, &zero_cand, &RegressionThresholds::default(), 100).unwrap();
    let threads = report
        .checks
        .iter()
        .find(|check| check.metric == "threads")
        .unwrap();
    assert!(threads.regressed);
    assert_eq!(threads.delta_percent, None);
}

#[test]
fn vram_regression_is_compared_when_present() {
    let mut baseline = sample(100_000, None, None, 10, 1, 1);
    baseline.vram_bytes = Some(64 * 1024 * 1024);
    let mut candidate = sample(100_000, None, None, 10, 1, 1);
    candidate.vram_bytes = Some(70 * 1024 * 1024);
    let report = compare_ab(
        &[baseline],
        &[candidate],
        &RegressionThresholds::default(),
        100,
    )
    .unwrap();
    assert!(report
        .regressions()
        .iter()
        .any(|check| check.metric == "vram"));
}

#[test]
fn snapshot_file_json_roundtrips() {
    let file = MetricSnapshotFile::new(vec![sample(100, Some(80), Some(120), 4, 50, 10)]);
    let json = file.to_json();
    let parsed = MetricSnapshotFile::from_json(&json).unwrap();
    assert_eq!(file, parsed);
    let value: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(value["schema_version"], 1);
}
