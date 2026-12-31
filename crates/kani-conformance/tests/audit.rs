use std::path::Path;

use kani_conformance::audit::{
    AuditReport, audit_binary, audit_manifests, audit_workspace, inspect_ldd_output,
    scan_lockfile_text, scan_manifest_text,
};
use kani_conformance::corpus::kani_root;
use kani_conformance::CheckStatus;

#[test]
fn workspace_manifests_and_lockfile_are_qt_free() {
    let root = kani_root();
    let checks = audit_manifests(&root);
    for id in ["manifests", "lockfile"] {
        let check = checks
            .iter()
            .find(|check| check.id == id)
            .unwrap_or_else(|| panic!("missing audit check {id}"));
        assert_eq!(check.status, CheckStatus::Pass, "{check:?}");
        assert!(check.findings.is_empty(), "{check:?}");
    }

    // Missing explicit binaries skip cleanly instead of failing the gate.
    let report = audit_workspace(&root, Some(Path::new("/tmp/kani-conformance-no-such-bin")));
    let binary = report
        .checks
        .iter()
        .find(|check| check.id == "binary")
        .expect("binary check");
    assert_eq!(binary.status, CheckStatus::Skip, "{binary:?}");
    assert!(!report.failed(), "{}", report.render_summary());
    assert_eq!(report.status(), CheckStatus::Pass);
    let parsed = AuditReport::from_json(&report.to_json()).unwrap();
    assert_eq!(parsed, report);
    assert!(audit_binary(&root, Some(Path::new("/tmp/kani-conformance-no-such-bin")))
        .status
        == CheckStatus::Skip);
}

#[test]
fn manifest_lockfile_and_ldd_scanners_report_forbidden_entries() {
    let manifest = "\
[dependencies]
# cxx-qt in a comment is ignored
serde = \"1\"
quickshell = \"0.1\"
cxx-qt = { version = \"0.7\" }
";
    let findings = scan_manifest_text("Cargo.toml", manifest);
    assert_eq!(findings.len(), 2, "{findings:?}");
    assert!(findings.iter().any(|finding| finding.contains("quickshell")));
    assert!(findings.iter().any(|finding| finding.contains("cxx-qt =")));
    assert!(scan_manifest_text("Cargo.toml", "cxx-qt-lib = \"0.7\"\n").len() == 1);
    assert!(scan_manifest_text("Cargo.toml", "# only comment quickshell\n").is_empty());
    // Substring/token boundaries avoid false positives in unrelated names.
    assert!(scan_manifest_text("Cargo.toml", "quick-xml = \"0.41\"\n").is_empty());

    let lock = "\
[[package]]
name = \"kani-conformance\"

[[package]]
name = \"cxx-qt\"

[[package]]
name = \"quickshell\"

[[package]]
name = \"quick-xml\"
";
    let lock_findings = scan_lockfile_text(lock);
    assert_eq!(lock_findings.len(), 2, "{lock_findings:?}");
    assert!(lock_findings.iter().any(|finding| finding.contains("cxx-qt")));
    assert!(lock_findings.iter().any(|finding| finding.contains("quickshell")));

    let ldd = "\
\tlinux-vdso.so.1 (0x00007fff)
\tlibQt6Core.so.6 => /usr/lib/libQt6Core.so.6 (0x00007f)
\tlibQRhi.so => /usr/lib/libQRhi.so (0x00007f)
\tlibmissing.so.1 => not found
\tlibc.so.6 => /usr/lib/libc.so.6 (0x00007f)
";
    let ldd_findings = inspect_ldd_output(ldd);
    assert_eq!(ldd_findings.len(), 3, "{ldd_findings:?}");
    assert!(ldd_findings.iter().any(|finding| finding.contains("libQt6")));
    assert!(ldd_findings.iter().any(|finding| finding.contains("libQRhi")));
    assert!(ldd_findings.iter().any(|finding| finding.contains("not found")));
    assert!(inspect_ldd_output("\tlibc.so.6 => /usr/lib/libc.so.6\n").is_empty());
}

#[test]
fn synthetic_workspace_with_forbidden_manifests_fails_audit() {
    let dir = std::env::temp_dir().join(format!(
        "kani-conformance-audit-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("crates/bad")).unwrap();
    std::fs::write(
        dir.join("Cargo.toml"),
        "[workspace]\nmembers = [\"crates/*\"]\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("crates/bad/Cargo.toml"),
        "[package]\nname = \"bad\"\n[dependencies]\ncxx-qt = \"0.7\"\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("Cargo.lock"),
        "[[package]]\nname = \"qs-wayland\"\n",
    )
    .unwrap();

    let report = audit_workspace(&dir, Some(Path::new("/tmp/kani-conformance-no-such-bin")));
    assert!(report.failed(), "{}", report.render_summary());
    let manifests = report
        .checks
        .iter()
        .find(|check| check.id == "manifests")
        .unwrap();
    assert_eq!(manifests.status, CheckStatus::Fail);
    assert!(manifests
        .findings
        .iter()
        .any(|finding| finding.contains("crates/bad/Cargo.toml")));
    let lockfile = report
        .checks
        .iter()
        .find(|check| check.id == "lockfile")
        .unwrap();
    assert_eq!(lockfile.status, CheckStatus::Fail);
    assert!(lockfile
        .findings
        .iter()
        .any(|finding| finding.contains("qs-wayland")));
    let _ = std::fs::remove_dir_all(&dir);
}
