// SPDX-License-Identifier: AGPL-3.0-only
//! Pure-Rust Qt-free cutover audit.
//!
//! This mirrors `scripts/check-no-qt.sh` without requiring a shell: active
//! workspace manifests (`Cargo.toml`, `crates/*/Cargo.toml`) and `Cargo.lock`
//! are scanned for Qt/cxx-qt/legacy crate references, and an optional built
//! `kani` binary is inspected with `ldd` when both the binary and `ldd` are
//! available. Missing binaries and missing `ldd` are reported as `skip`, never
//! as failures.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};

use crate::report::CheckStatus;

/// Word-boundary forbidden manifest tokens (matching `check-no-qt.sh`).
const FORBIDDEN_WORD_TOKENS: &[&str] = &["cxx", "cxx-qt", "cxx-qt-lib", "cxx-qt-build"];
/// Substring forbidden manifest tokens (matching `check-no-qt.sh`).
const FORBIDDEN_SUBSTRING_TOKENS: &[&str] = &["quickshell", "qs-dbus", "qs-wayland"];
/// Exact `Cargo.lock` package names rejected by the cutover gate.
const FORBIDDEN_LOCK_PACKAGES: &[&str] = &[
    "cxx",
    "cxx-qt",
    "cxx-qt-lib",
    "cxx-qt-build",
    "quickshell",
    "qs-dbus",
    "qs-wayland",
];

/// One audit check with its structured findings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditCheck {
    pub id: String,
    pub status: CheckStatus,
    pub detail: String,
    #[serde(default)]
    pub findings: Vec<String>,
}

impl AuditCheck {
    pub fn pass(id: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            status: CheckStatus::Pass,
            detail: detail.into(),
            findings: Vec::new(),
        }
    }

    pub fn fail(
        id: impl Into<String>,
        detail: impl Into<String>,
        findings: Vec<String>,
    ) -> Self {
        Self {
            id: id.into(),
            status: CheckStatus::Fail,
            detail: detail.into(),
            findings,
        }
    }

    pub fn skip(id: impl Into<String>, detail: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            status: CheckStatus::Skip,
            detail: detail.into(),
            findings: Vec::new(),
        }
    }
}

/// Complete Qt-free audit result.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AuditReport {
    pub workspace_root: String,
    pub checks: Vec<AuditCheck>,
}

impl AuditReport {
    pub fn status(&self) -> CheckStatus {
        if self.checks.iter().any(|check| check.status == CheckStatus::Fail) {
            CheckStatus::Fail
        } else if self.checks.iter().all(|check| check.status == CheckStatus::Skip) {
            CheckStatus::Skip
        } else {
            CheckStatus::Pass
        }
    }

    pub fn failed(&self) -> bool {
        self.status() == CheckStatus::Fail
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("audit report is serializable")
    }

    pub fn from_json(input: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(input)
    }

    pub fn render_summary(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!(
            "Qt-free audit for {}: {}\n",
            self.workspace_root,
            self.status().as_str()
        ));
        for check in &self.checks {
            out.push_str(&format!(
                "  {:<10} {:<10} {}\n",
                check.id,
                check.status.as_str(),
                check.detail
            ));
            for finding in &check.findings {
                out.push_str(&format!("    - {finding}\n"));
            }
        }
        out
    }
}

/// Returns true for every line-level forbidden manifest token.
fn line_matches_forbidden_token(line: &str) -> bool {
    let bytes = line.as_bytes();
    for token in FORBIDDEN_SUBSTRING_TOKENS {
        if line.contains(token) {
            return true;
        }
    }
    for token in FORBIDDEN_WORD_TOKENS {
        let needle = token.as_bytes();
        let mut start = 0usize;
        while let Some(offset) = line[start..].find(token) {
            let index = start + offset;
            let end = index + needle.len();
            let before_ok = index == 0 || !is_regex_word_char(bytes[index - 1]);
            let after_ok = end == bytes.len() || !is_regex_word_char(bytes[end]);
            if before_ok && after_ok {
                return true;
            }
            start = end;
        }
    }
    false
}

/// Matches the `[^a-z-]` boundary used by `scripts/check-no-qt.sh`.
fn is_regex_word_char(byte: u8) -> bool {
    byte.is_ascii_lowercase() || byte == b'-'
}

/// Scan one manifest for forbidden Qt/cxx-qt/legacy references.
///
/// Comment-only lines are ignored, matching `grep -vE ':[[:space:]]*#'` in the
/// shell script.
pub fn scan_manifest_text(label: &str, text: &str) -> Vec<String> {
    let mut findings = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if line.trim_start().starts_with('#') {
            continue;
        }
        if line_matches_forbidden_token(line) {
            findings.push(format!("{label}:{}: {}", index + 1, line.trim()));
        }
    }
    findings
}

/// Scan a `Cargo.lock` for forbidden package names.
pub fn scan_lockfile_text(text: &str) -> Vec<String> {
    let mut findings = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix("name = \"") else {
            continue;
        };
        let Some(name) = rest.strip_suffix('"') else {
            continue;
        };
        if FORBIDDEN_LOCK_PACKAGES.contains(&name) {
            findings.push(format!("Cargo.lock:{}: {}", index + 1, trimmed));
        }
    }
    findings
}

/// Inspect the textual output of `ldd` for Qt/QRhi links and unresolved deps.
pub fn inspect_ldd_output(output: &str) -> Vec<String> {
    let mut findings = Vec::new();
    for line in output.lines() {
        if line.contains("libQt6") || line.contains("libQRhi") {
            findings.push(format!("links Qt/QRhi: {}", line.trim()));
        } else if line.contains("not found") {
            findings.push(format!("unresolved library: {}", line.trim()));
        }
    }
    findings
}

fn workspace_manifest_paths(root: &Path) -> Vec<PathBuf> {
    let mut paths = vec![root.join("Cargo.toml")];
    let crates_dir = root.join("crates");
    if let Ok(entries) = fs::read_dir(&crates_dir) {
        let mut crate_dirs: Vec<PathBuf> = entries
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.is_dir())
            .collect();
        crate_dirs.sort();
        for dir in crate_dirs {
            let manifest = dir.join("Cargo.toml");
            if manifest.is_file() {
                paths.push(manifest);
            }
        }
    }
    paths
}

fn display_relative(root: &Path, path: &Path) -> String {
    path.strip_prefix(root)
        .unwrap_or(path)
        .components()
        .map(|part| part.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

/// Audit manifests and `Cargo.lock` in a workspace root.
pub fn audit_manifests(root: &Path) -> Vec<AuditCheck> {
    let mut checks = Vec::new();
    let mut manifest_findings = Vec::new();
    let mut manifest_count = 0usize;
    for path in workspace_manifest_paths(root) {
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        manifest_count += 1;
        let label = display_relative(root, &path);
        manifest_findings.extend(scan_manifest_text(&label, &text));
    }
    if manifest_count == 0 {
        checks.push(AuditCheck::skip(
            "manifests",
            format!("no Cargo manifests found under {}", root.display()),
        ));
    } else if manifest_findings.is_empty() {
        checks.push(AuditCheck::pass(
            "manifests",
            format!("scanned {manifest_count} workspace manifest(s); no Qt/cxx-qt references"),
        ));
    } else {
        checks.push(AuditCheck::fail(
            "manifests",
            format!("{} forbidden reference(s) in workspace manifests", manifest_findings.len()),
            manifest_findings,
        ));
    }

    let lock_path = root.join("Cargo.lock");
    match fs::read_to_string(&lock_path) {
        Ok(text) => {
            let findings = scan_lockfile_text(&text);
            if findings.is_empty() {
                checks.push(AuditCheck::pass(
                    "lockfile",
                    "Cargo.lock has no cxx/cxx-qt or legacy Quickshell crates",
                ));
            } else {
                checks.push(AuditCheck::fail(
                    "lockfile",
                    format!("{} forbidden package(s) in Cargo.lock", findings.len()),
                    findings,
                ));
            }
        }
        Err(error) => checks.push(AuditCheck::skip(
            "lockfile",
            format!("Cargo.lock unavailable: {error}"),
        )),
    }
    checks
}

fn find_binary(root: &Path, explicit: Option<&Path>) -> Option<PathBuf> {
    if let Some(path) = explicit {
        return Some(path.to_path_buf());
    }
    if let Some(from_env) = std::env::var_os("KANI_BIN") {
        let path = PathBuf::from(from_env);
        if path.is_file() {
            return Some(path);
        }
    }
    for relative in ["target/release/Kani", "target/debug/Kani"] {
        let path = root.join(relative);
        if path.is_file() {
            return Some(path);
        }
    }
    None
}

/// Inspect a built binary with `ldd` when available; skip cleanly otherwise.
pub fn audit_binary(root: &Path, explicit: Option<&Path>) -> AuditCheck {
    let Some(path) = find_binary(root, explicit) else {
        return AuditCheck::skip(
            "binary",
            "no kani binary found (checked target/release/Kani, target/debug/Kani)",
        );
    };
    if !path.is_file() {
        return AuditCheck::skip(
            "binary",
            format!("binary {} does not exist", path.display()),
        );
    }
    let output = match Command::new("ldd").arg(&path).output() {
        Ok(output) => output,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return AuditCheck::skip("binary", "ldd unavailable; binary inspection skipped");
        }
        Err(error) => {
            return AuditCheck::skip(
                "binary",
                format!("could not run ldd on {}: {error}", path.display()),
            );
        }
    };
    let deps = String::from_utf8_lossy(&output.stdout);
    let findings = inspect_ldd_output(&deps);
    if findings.is_empty() {
        AuditCheck::pass(
            "binary",
            format!("{} links no libQt6/libQRhi and has no unresolved libraries", path.display()),
        )
    } else {
        AuditCheck::fail(
            "binary",
            format!("{} failed ldd inspection", path.display()),
            findings,
        )
    }
}

/// Run the full Qt-free audit (manifests, lockfile, optional binary).
pub fn audit_workspace(root: &Path, binary: Option<&Path>) -> AuditReport {
    let mut checks = audit_manifests(root);
    checks.push(audit_binary(root, binary));
    AuditReport {
        workspace_root: root.display().to_string(),
        checks,
    }
}
