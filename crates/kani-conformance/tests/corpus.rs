use std::path::{Path, PathBuf};

use kani_conformance::corpus::{
    KABUTO_SKIPPED_DIRS, collect_qml_files, kani_root, locate_kabuto_root, parse_corpus,
};
use kani_conformance::CorpusRoot;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

#[test]
fn kani_corpus_parses_without_failures() {
    let root = kani_root();
    let report = parse_corpus(&root, "kani", &[]).expect("Kani workspace is readable");
    println!(
        "kani: parsed {} QML files, {} failures",
        report.files_scanned,
        report.failures.len()
    );
    assert!(report.files_scanned > 0, "no .qml files found under the Kani workspace");
    assert!(
        report.failures.is_empty(),
        "Kani QML parse failures:\n{}",
        format_failures(&report.failures)
    );
}

#[test]
fn kabuto_corpus_parses_without_failures_when_present() {
    let root = match locate_kabuto_root() {
        CorpusRoot::Found(root) => root,
        CorpusRoot::Missing(path) => {
            eprintln!(
                "skipping kabuto-shell corpus: {} not found (set QML_SYNTAX_KABUTO_ROOT to enable)",
                path.display()
            );
            return;
        }
    };
    let report = parse_corpus(&root, "kabuto-shell", KABUTO_SKIPPED_DIRS)
        .expect("kabuto-shell corpus is readable");
    println!(
        "kabuto-shell: parsed {} QML files, {} failures",
        report.files_scanned,
        report.failures.len()
    );
    assert!(report.files_scanned > 0, "no .qml files found in kabuto-shell");
    assert!(
        report.failures.is_empty(),
        "kabuto-shell QML parse failures:\n{}",
        format_failures(&report.failures)
    );
}

#[test]
fn reports_parse_failures_with_relative_paths() {
    let report = parse_corpus(&fixture("broken/dist"), "broken-fixture", &[]).expect("fixture readable");
    assert_eq!(report.files_scanned, 1);
    assert_eq!(report.failures.len(), 1);
    assert_eq!(report.failures[0].file, "Broken.qml");
    assert!(!report.failures[0].error.is_empty());
    assert!(!report.is_ok());
}

#[test]
fn collect_qml_files_is_sorted_and_skips_generated_dirs() {
    let files = collect_qml_files(&fixture("corpus"), &[]).expect("fixture readable");
    let relative: Vec<&str> = files.iter().map(|file| file.relative.as_str()).collect();
    assert_eq!(relative, vec!["Main.qml", "components/Widget.qml"]);
}

fn format_failures(failures: &[kani_conformance::ParseFailure]) -> String {
    failures
        .iter()
        .map(|failure| format!("  {}: {}", failure.file, failure.error))
        .collect::<Vec<_>>()
        .join("\n")
}
