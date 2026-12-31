//! Pure scene/screenshot manifest model for future visual tests.
//!
//! No display, GPU or image encoder is required here: the manifest describes
//! scenarios and expected captures, and a small pure RGBA diff helper drives
//! tolerance checks.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// Version of the scene manifest schema.
pub const SCENE_SCHEMA_VERSION: u32 = 1;

/// Logical and physical viewport of a visual scenario.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Viewport {
    pub width: u32,
    pub height: u32,
    /// Device pixel ratio in thousandths (1000 = 1.0) to keep JSON exact.
    pub scale_milli: u32,
}

impl Viewport {
    pub fn pixels(&self) -> Option<(u32, u32)> {
        if self.width == 0 || self.height == 0 || self.scale_milli == 0 {
            return None;
        }
        let width = (self.width as u64 * self.scale_milli as u64).div_ceil(1000);
        let height = (self.height as u64 * self.scale_milli as u64).div_ceil(1000);
        Some((width as u32, height as u32))
    }
}

/// Tolerance for comparing two RGBA frames.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageTolerance {
    /// Maximum per-channel delta (0..=255) considered equal.
    pub max_channel_delta: u8,
    /// Maximum fraction of differing pixels in millionths (10_000 = 1%).
    pub max_changed_pixels_ppm: u32,
}

impl Default for ImageTolerance {
    fn default() -> Self {
        Self {
            max_channel_delta: 2,
            max_changed_pixels_ppm: 10_000,
        }
    }
}

/// Expected screenshot for a scenario.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ScreenshotExpectation {
    /// Relative path of the checked-in reference PNG.
    pub reference: String,
    pub width: u32,
    pub height: u32,
    pub tolerance: ImageTolerance,
}

/// Optional structural hints recorded alongside a screenshot.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SceneExpectation {
    pub root_type: Option<String>,
    pub min_nodes: Option<usize>,
    pub required_text: Vec<String>,
}

/// One visual test scenario.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SceneScenario {
    pub id: String,
    pub description: String,
    /// QML entry point relative to the scenario root.
    pub qml: String,
    pub viewport: Viewport,
    /// Headless ticks to advance before capturing.
    pub settle_ticks: u32,
    /// Deterministic environment overrides (never inherited from the session).
    pub env: BTreeMap<String, String>,
    pub screenshot: ScreenshotExpectation,
    pub scene: SceneExpectation,
}

/// A complete manifest of visual scenarios.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SceneManifest {
    pub schema_version: u32,
    pub scenarios: Vec<SceneScenario>,
}

impl SceneManifest {
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("manifest is serializable")
    }

    pub fn from_json(input: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(input)
    }

    /// Validate structural invariants; returns all problems found.
    pub fn validate(&self) -> Vec<String> {
        let mut problems = Vec::new();
        if self.schema_version != SCENE_SCHEMA_VERSION {
            problems.push(format!(
                "unsupported schema_version {} (expected {})",
                self.schema_version, SCENE_SCHEMA_VERSION
            ));
        }
        if self.scenarios.is_empty() {
            problems.push("manifest has no scenarios".to_string());
        }
        let mut seen = std::collections::BTreeSet::new();
        for scenario in &self.scenarios {
            if scenario.id.is_empty() {
                problems.push("scenario with empty id".to_string());
            } else if !seen.insert(scenario.id.as_str()) {
                problems.push(format!("duplicate scenario id '{}'", scenario.id));
            }
            if scenario.screenshot.width != 0
                && scenario.screenshot.width != scenario.viewport.width
            {
                problems.push(format!(
                    "scenario '{}' screenshot width {} differs from viewport width {}",
                    scenario.id, scenario.screenshot.width, scenario.viewport.width
                ));
            }
            if scenario.screenshot.height != 0
                && scenario.screenshot.height != scenario.viewport.height
            {
                problems.push(format!(
                    "scenario '{}' screenshot height {} differs from viewport height {}",
                    scenario.id, scenario.screenshot.height, scenario.viewport.height
                ));
            }
            if scenario.viewport.pixels().is_none() {
                problems.push(format!("scenario '{}' has invalid viewport", scenario.id));
            }
            for (label, path) in [("qml", &scenario.qml), ("reference", &scenario.screenshot.reference)] {
                if path.is_empty() {
                    problems.push(format!("scenario '{}' has empty {label} path", scenario.id));
                } else if path.starts_with('/') || path.split('/').any(|part| part == "..") {
                    problems.push(format!(
                        "scenario '{}' {label} path must be relative without '..': {path}",
                        scenario.id
                    ));
                }
            }
        }
        problems
    }
}

/// A concrete RGBA frame produced by a future harness.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapturedFrame {
    pub width: u32,
    pub height: u32,
    /// Row-major RGBA8 pixels (`width * height * 4` bytes).
    pub rgba: Vec<u8>,
}

impl CapturedFrame {
    pub fn new(width: u32, height: u32, rgba: Vec<u8>) -> Result<Self, String> {
        let expected = width as usize * height as usize * 4;
        if width == 0 || height == 0 {
            return Err("frame dimensions must be non-zero".to_string());
        }
        if rgba.len() != expected {
            return Err(format!(
                "frame buffer has {} bytes, expected {expected} for {width}x{height}",
                rgba.len()
            ));
        }
        Ok(Self {
            width,
            height,
            rgba,
        })
    }
}

/// Pure screenshot comparison result.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameDiff {
    pub total_pixels: u64,
    pub changed_pixels: u64,
    pub max_channel_delta: u8,
    pub changed_pixels_ppm: u32,
}

impl FrameDiff {
    pub fn within(&self, tolerance: &ImageTolerance) -> bool {
        self.max_channel_delta <= tolerance.max_channel_delta
            && self.changed_pixels_ppm <= tolerance.max_changed_pixels_ppm
    }
}

/// Compare two RGBA frames using per-channel tolerance.
pub fn diff_frames(
    expected: &CapturedFrame,
    actual: &CapturedFrame,
    tolerance: &ImageTolerance,
) -> Result<FrameDiff, String> {
    if expected.width != actual.width || expected.height != actual.height {
        return Err(format!(
            "frame size mismatch: {}x{} vs {}x{}",
            expected.width, expected.height, actual.width, actual.height
        ));
    }
    let total_pixels = expected.width as u64 * expected.height as u64;
    let mut changed_pixels = 0u64;
    let mut max_delta = 0u8;
    for (want, got) in expected
        .rgba
        .chunks_exact(4)
        .zip(actual.rgba.chunks_exact(4))
    {
        let mut pixel_changed = false;
        for channel in 0..4 {
            let delta = want[channel].abs_diff(got[channel]);
            max_delta = max_delta.max(delta);
            if delta > tolerance.max_channel_delta {
                pixel_changed = true;
            }
        }
        if pixel_changed {
            changed_pixels += 1;
        }
    }
    let changed_pixels_ppm = if total_pixels == 0 {
        0
    } else {
        (changed_pixels.saturating_mul(1_000_000) / total_pixels) as u32
    };
    Ok(FrameDiff {
        total_pixels,
        changed_pixels,
        max_channel_delta: max_delta,
        changed_pixels_ppm,
    })
}

/// Future harness interface: implementations live outside this crate and must
/// not require a display in unit tests.
pub trait ScreenshotHarness {
    type Error: std::fmt::Display;

    fn capture(&mut self, scenario: &SceneScenario) -> Result<CapturedFrame, Self::Error>;
}
