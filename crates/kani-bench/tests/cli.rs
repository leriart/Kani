// SPDX-License-Identifier: AGPL-3.0-only
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let base = std::env::temp_dir();
        let dir = base.join(format!(
            "kani-bench-cli-test-{}-{}-{}",
            std::process::id(),
            tag,
            NEXT_ID.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn path(&self) -> &PathBuf {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn bin() -> &'static str {
    env!("CARGO_BIN_EXE_kani-bench")
}

#[test]
fn cli_parse_json_output_file_and_schema() {
    let tmp = TempDir::new("parse");
    let corpus = tmp.path().join("corpus");
    fs::create_dir_all(&corpus).unwrap();
    fs::write(corpus.join("Main.qml"), "import QtQuick\nItem {}\n").unwrap();
    let missing = tmp.path().join("no-kabuto");
    let out_file = tmp.path().join("out/report.json");

    let output = Command::new(bin())
        .args([
            "parse",
            "--quick",
            "--runs",
            "1",
            "--json",
            "--kani-root",
            corpus.to_str().unwrap(),
            "--kabuto-root",
            missing.to_str().unwrap(),
            "--output",
            out_file.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(output.stdout.is_empty());
    let text = fs::read_to_string(&out_file).unwrap();
    let value: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert_eq!(value["schema_version"], 1);
    assert_eq!(value["tool"], "kani-bench");
    assert_eq!(value["mode"], "quick");
    assert_eq!(value["runs"], 1);
    assert_eq!(value["parse"]["total_files"], 1);
    assert_eq!(value["parse"]["total_failures"], 0);
    assert_eq!(value["parse"]["corpora"][0]["label"], "kani");
    assert_eq!(value["parse"]["corpora"][0]["files"], 1);
    assert_eq!(value["parse"]["corpora"][1]["label"], "kabuto-shell");
    assert_eq!(value["parse"]["corpora"][1]["present"], false);
    assert!(value["startup"].is_null());
    assert!(value["footprint"].is_null());
}

#[test]
fn cli_human_async_quick_and_help_version() {
    let output = Command::new(bin())
        .args(["async", "--quick", "--runs", "1"])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("Async Loader time-slicing"), "{stdout}");
    assert!(stdout.contains("pause/resume:"), "{stdout}");
    assert!(stdout.contains("sync"), "{stdout}");

    let help = Command::new(bin()).arg("--help").output().unwrap();
    assert!(help.status.success());
    assert!(String::from_utf8_lossy(&help.stdout).contains("usage: kani-bench"));

    let version = Command::new(bin()).arg("--version").output().unwrap();
    assert!(version.status.success());
    assert!(String::from_utf8_lossy(&version.stdout).contains("kani-bench"));

    let bad = Command::new(bin())
        .args(["parse", "--bogus"])
        .output()
        .unwrap();
    assert!(!bad.status.success());
    assert_eq!(bad.status.code(), Some(2));
}

#[test]
fn cli_footprint_json_with_temp_binary_and_bundle() {
    let tmp = TempDir::new("footprint");
    let workspace = tmp.path().join("ws");
    fs::create_dir_all(workspace.join("crates/demo/src")).unwrap();
    fs::write(workspace.join("crates/demo/Cargo.toml"), "[package]\nname=\"demo\"\n").unwrap();
    fs::write(workspace.join("crates/demo/src/lib.rs"), "pub fn demo() {}\n").unwrap();
    let bin_file = tmp.path().join("Kani");
    fs::write(&bin_file, b"fake").unwrap();
    let bundle = tmp.path().join("qt.tar.gz");
    fs::write(&bundle, vec![0u8; 4096]).unwrap();

    let output = Command::new(bin())
        .args([
            "footprint",
            "--json",
            "--kani-root",
            workspace.to_str().unwrap(),
            "--binary",
            bin_file.to_str().unwrap(),
            "--qt-bundle",
            bundle.to_str().unwrap(),
        ])
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(value["footprint"]["binary"]["present"], true);
    assert_eq!(value["footprint"]["binary"]["size_bytes"], 4);
    assert_eq!(value["footprint"]["binary"]["has_qt"], false);
    assert_eq!(value["footprint"]["qt_bundle_reference"]["source"], "local_archive");
    assert_eq!(value["footprint"]["qt_bundle_reference"]["bytes"], 4096);
    assert_eq!(value["footprint"]["source"]["crates"], 1);
    assert_eq!(value["footprint"]["source"]["rust_files"], 1);
    assert_eq!(value["footprint"]["source"]["rust_lines"], 1);
    assert!(value["parse"].is_null());
}
