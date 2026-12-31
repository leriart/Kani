// SPDX-License-Identifier: AGPL-3.0-only
//! Environment discovery, temporary directories and tiny OS helpers.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

static NEXT_TEMP: AtomicU64 = AtomicU64::new(0);

/// A temporary directory that removes itself on drop.
pub(crate) struct TempDir {
    path: PathBuf,
}

impl TempDir {
    pub(crate) fn new(tag: &str) -> Result<Self, String> {
        let base = std::env::temp_dir();
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = base.join(format!(
            "kani-bench-{}-{}-{}-{}",
            std::process::id(),
            tag,
            nanos,
            NEXT_TEMP.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&path)
            .map_err(|e| format!("create temp dir {}: {e}", path.display()))?;
        Ok(Self { path })
    }

    pub(crate) fn child(&self, name: impl AsRef<Path>) -> PathBuf {
        self.path.join(name)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

/// Adapter metadata captured from the renderer, kept serializable for JSON.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdapterInfoReport {
    pub name: String,
    pub vendor: u32,
    pub device: u32,
    pub backend: String,
    pub device_type: String,
    pub driver: String,
    pub driver_info: String,
}

/// Host environment recorded alongside every benchmark report.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Environment {
    pub os: String,
    pub kernel: String,
    pub arch: String,
    pub cpu_model: String,
    pub cpu_threads: usize,
    pub memory_total_bytes: u64,
    pub rustc: String,
    pub build_profile: String,
    pub adapter: Option<AdapterInfoReport>,
}

impl Environment {
    pub(crate) fn detect() -> Self {
        let os = read_os_pretty_name().unwrap_or_else(|| std::env::consts::OS.to_string());
        let kernel = fs::read_to_string("/proc/sys/kernel/osrelease")
            .map(|s| s.trim().to_string())
            .unwrap_or_else(|_| "unknown".to_string());
        let cpu_model = read_cpu_model().unwrap_or_else(|| "unknown".to_string());
        let cpu_threads = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(0);
        let memory_total_bytes = read_mem_total_bytes().unwrap_or(0);
        Self {
            os,
            kernel,
            arch: std::env::consts::ARCH.to_string(),
            cpu_model,
            cpu_threads,
            memory_total_bytes,
            rustc: rustc_version(),
            build_profile: if cfg!(debug_assertions) {
                "debug".to_string()
            } else {
                "release".to_string()
            },
            adapter: None,
        }
    }
}

fn read_os_pretty_name() -> Option<String> {
    let text = fs::read_to_string("/etc/os-release").ok()?;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("PRETTY_NAME=") {
            return Some(rest.trim().trim_matches('"').to_string());
        }
    }
    None
}

fn read_cpu_model() -> Option<String> {
    let text = fs::read_to_string("/proc/cpuinfo").ok()?;
    for line in text.lines() {
        if let Some((key, value)) = line.split_once(':') {
            if key.trim() == "model name" {
                return Some(value.trim().to_string());
            }
        }
    }
    None
}

fn read_mem_total_bytes() -> Option<u64> {
    let text = fs::read_to_string("/proc/meminfo").ok()?;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            let kb: u64 = rest.split_whitespace().next()?.parse().ok()?;
            return Some(kb.saturating_mul(1024));
        }
    }
    None
}

fn rustc_version() -> String {
    static CACHE: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    CACHE
        .get_or_init(|| {
            Command::new("rustc")
                .arg("--version")
                .output()
                .ok()
                .filter(|out| out.status.success())
                .and_then(|out| String::from_utf8(out.stdout).ok())
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "unknown".to_string())
        })
        .clone()
}

/// Current and peak resident set size of this process, in bytes.
pub(crate) fn read_self_rss() -> (u64, u64) {
    #[cfg(target_os = "linux")]
    {
        if let Ok(text) = fs::read_to_string("/proc/self/status") {
            let mut rss_kb = 0u64;
            let mut peak_kb = 0u64;
            for line in text.lines() {
                if let Some(rest) = line.strip_prefix("VmRSS:") {
                    rss_kb = rest
                        .split_whitespace()
                        .next()
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(0);
                } else if let Some(rest) = line.strip_prefix("VmHWM:") {
                    peak_kb = rest
                        .split_whitespace()
                        .next()
                        .and_then(|v| v.parse().ok())
                        .unwrap_or(0);
                }
            }
            return (rss_kb * 1024, peak_kb * 1024);
        }
        (0, 0)
    }
    #[cfg(not(target_os = "linux"))]
    {
        (kani_render::current_rss_bytes(), 0)
    }
}

/// Workspace root used when no explicit `--kani-root` is provided.
pub fn default_kani_root() -> PathBuf {
    if let Some(root) = std::env::var_os("KANI_ROOT") {
        if !root.is_empty() {
            return PathBuf::from(root);
        }
    }
    let compiled = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .unwrap_or(Path::new("."))
        .to_path_buf();
    if compiled.join("Cargo.toml").is_file() {
        return compiled;
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
}

/// Resolve the Kabuto Shell checkout root without failing when it is absent.
pub fn default_kabuto_root() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    for key in ["QML_RUNTIME_KABUTO_ROOT", "QML_SYNTAX_KABUTO_ROOT"] {
        if let Some(value) = std::env::var_os(key) {
            if !value.is_empty() {
                candidates.push(PathBuf::from(value));
            }
        }
    }
    let kani = default_kani_root();
    if let Some(parent) = kani.parent() {
        candidates.push(parent.join("kabuto-shell"));
    }
    candidates.push(PathBuf::from("/home/lerit/Documentos/GitHub/kabuto-shell"));
    candidates.into_iter().find(|path| path.is_dir())
}

/// Median of a non-empty slice of finite floats. Returns 0 for an empty slice.
pub(crate) fn median(values: &[f64]) -> f64 {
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
