use std::path::{Path, PathBuf};
use std::process::Command;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

fn binary() -> Command {
    Command::new(env!("CARGO_BIN_EXE_kani-conformance"))
}

#[test]
fn cli_inventory_json_matches_golden_snapshot() {
    let output = binary()
        .args([
            "inventory",
            "--root",
            fixture("corpus").to_str().unwrap(),
            "--label",
            "sample-fixture",
            "--json",
        ])
        .output()
        .expect("run kani-conformance");
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    let golden =
        std::fs::read_to_string(fixture("inventory.golden.json")).expect("golden snapshot");
    assert_eq!(stdout.trim_end(), golden.trim_end());
}

#[test]
fn cli_parse_exits_non_zero_on_parse_failure() {
    let ok = binary()
        .args(["parse", "--root", fixture("corpus").to_str().unwrap()])
        .output()
        .expect("run kani-conformance");
    assert!(ok.status.success(), "{ok:?}");

    let bad = binary()
        .args(["parse", "--root", fixture("broken/dist").to_str().unwrap()])
        .output()
        .expect("run kani-conformance");
    assert!(!bad.status.success());
    let stderr = String::from_utf8(bad.stderr).unwrap();
    assert!(stderr.contains("Broken.qml"), "{stderr}");
}

#[test]
fn cli_inventory_summary_is_human_readable() {
    let output = binary()
        .args([
            "inventory",
            "--root",
            fixture("corpus").to_str().unwrap(),
            "--label",
            "sample-fixture",
        ])
        .output()
        .expect("run kani-conformance");
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(stdout.contains("QML API inventory for sample-fixture: 2 files parsed, 0 parse failures"));
    assert!(stdout.contains("handlers:"));
}

#[test]
fn cli_inventory_rejects_missing_root_argument() {
    let output = binary()
        .args(["inventory", "--root"])
        .output()
        .expect("run kani-conformance");
    assert_eq!(output.status.code(), Some(2));
    assert!(String::from_utf8(output.stderr)
        .unwrap()
        .contains("--root requires a value"));
}

#[test]
fn cli_soak_quick_run_passes_and_emits_machine_readable_report() {
    let output = binary()
        .args([
            "soak",
            "--iterations",
            "4",
            "--real-fixtures",
            "1",
            "--json",
        ])
        .output()
        .expect("run kani-conformance soak");
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    let outcome: kani_conformance::SoakOutcome = serde_json::from_str(&stdout).unwrap();
    assert!(outcome.passed());
    assert_eq!(outcome.config.iterations, 4);
    assert_eq!(outcome.config.real_fixture_iterations, 1);
    for check in &outcome.report.checks {
        assert_ne!(check.status, kani_conformance::CheckStatus::Fail, "{check:?}");
    }
    assert!(outcome
        .report
        .checks
        .iter()
        .any(|check| check.id == "session-reload"));

    let human = binary()
        .args(["soak", "--iterations", "2", "--real-fixtures", "1"])
        .output()
        .expect("run human soak");
    assert!(human.status.success(), "{human:?}");
    let stdout = String::from_utf8(human.stdout).unwrap();
    assert!(stdout.contains("# Kani headless soak"));
    assert!(stdout.contains("`engine-cycle`"));
    assert!(stdout.contains("RSS:"));
}

#[test]
fn cli_audit_reports_qt_free_workspace() {
    let output = binary()
        .args(["audit", "--json"])
        .output()
        .expect("run kani-conformance audit");
    assert!(output.status.success(), "{output:?}");
    let stdout = String::from_utf8(output.stdout).unwrap();
    let report: kani_conformance::AuditReport = serde_json::from_str(&stdout).unwrap();
    assert!(!report.failed(), "{stdout}");
    assert!(report
        .checks
        .iter()
        .any(|check| check.id == "manifests" && check.status == kani_conformance::CheckStatus::Pass));
    assert!(report
        .checks
        .iter()
        .any(|check| check.id == "lockfile" && check.status == kani_conformance::CheckStatus::Pass));
    assert!(report
        .checks
        .iter()
        .any(|check| check.id == "binary"));

    let human = binary()
        .args(["audit"])
        .output()
        .expect("run human audit");
    assert!(human.status.success(), "{human:?}");
    let stdout = String::from_utf8(human.stdout).unwrap();
    assert!(stdout.contains("Qt-free audit"));
    assert!(stdout.contains("manifests"));
}

#[test]
fn cli_rejects_unknown_options_and_zero_iterations() {
    let unknown = binary()
        .args(["soak", "--bogus"])
        .output()
        .expect("run kani-conformance");
    assert_eq!(unknown.status.code(), Some(2));
    let zero = binary()
        .args(["soak", "--iterations", "0"])
        .output()
        .expect("run kani-conformance");
    assert_eq!(zero.status.code(), Some(2));
    let bad_audit = binary()
        .args(["audit", "--bogus"])
        .output()
        .expect("run kani-conformance");
    assert_eq!(bad_audit.status.code(), Some(2));
}
