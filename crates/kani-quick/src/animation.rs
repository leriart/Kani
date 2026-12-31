// SPDX-License-Identifier: AGPL-3.0-only
//! QtQuick-compatible easing curves, property animations, animation
//! containers (`SequentialAnimation`, `ParallelAnimation`, `PauseAnimation`),
//! loops, pause/resume and `Behavior on` tracking.
//!
//! The engine is deterministic: frames are driven by explicit
//! [`AnimationEngine::tick`] calls with a millisecond delta; values are applied
//! through a [`PropertySink`] (implemented for [`ItemArena`] and for an
//! in-memory test sink).

use crate::item::{ItemArena, ItemId};
use crate::value::{Color, QuickValue};
use std::collections::BTreeMap;

// ----------------------------------------------------------------------
// Easing curves
// ----------------------------------------------------------------------

/// Easing curves matching the Qt `QEasingCurve`/QML `Easing` set.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Easing {
    Linear,
    InQuad,
    OutQuad,
    InOutQuad,
    InCubic,
    OutCubic,
    InOutCubic,
    InQuart,
    OutQuart,
    InOutQuart,
    InQuint,
    OutQuint,
    InOutQuint,
    InSine,
    OutSine,
    InOutSine,
    /// Symmetric cosine curve (identical to `InOutSine`).
    Cosine,
    InExpo,
    OutExpo,
    InOutExpo,
    InCirc,
    OutCirc,
    InOutCirc,
    InElastic,
    OutElastic,
    InOutElastic,
    InBack,
    OutBack,
    InOutBack,
    InBounce,
    OutBounce,
    InOutBounce,
    /// CSS-style cubic Bézier easing (`cubic-bezier(x1, y1, x2, y2)`).
    CubicBezier {
        x1: f32,
        y1: f32,
        x2: f32,
        y2: f32,
    },
}

impl Default for Easing {
    fn default() -> Self {
        Easing::Linear
    }
}

impl Easing {
    /// Parse a QML `Easing.*` name (e.g. `"InOutCubic"`, `"OutElastic"`).
    pub fn from_name(name: &str) -> Option<Easing> {
        let e = match name {
            "Linear" => Easing::Linear,
            "InQuad" => Easing::InQuad,
            "OutQuad" => Easing::OutQuad,
            "InOutQuad" => Easing::InOutQuad,
            "InCubic" => Easing::InCubic,
            "OutCubic" => Easing::OutCubic,
            "InOutCubic" => Easing::InOutCubic,
            "InQuart" => Easing::InQuart,
            "OutQuart" => Easing::OutQuart,
            "InOutQuart" => Easing::InOutQuart,
            "InQuint" => Easing::InQuint,
            "OutQuint" => Easing::OutQuint,
            "InOutQuint" => Easing::InOutQuint,
            "InSine" => Easing::InSine,
            "OutSine" => Easing::OutSine,
            "InOutSine" => Easing::InOutSine,
            "Cosine" => Easing::Cosine,
            "InExpo" => Easing::InExpo,
            "OutExpo" => Easing::OutExpo,
            "InOutExpo" => Easing::InOutExpo,
            "InCirc" => Easing::InCirc,
            "OutCirc" => Easing::OutCirc,
            "InOutCirc" => Easing::InOutCirc,
            "InElastic" => Easing::InElastic,
            "OutElastic" => Easing::OutElastic,
            "InOutElastic" => Easing::InOutElastic,
            "InBack" => Easing::InBack,
            "OutBack" => Easing::OutBack,
            "InOutBack" => Easing::InOutBack,
            "InBounce" => Easing::InBounce,
            "OutBounce" => Easing::OutBounce,
            "InOutBounce" => Easing::InOutBounce,
            _ => return None,
        };
        Some(e)
    }

    /// All built-in names (excluding the parametric `CubicBezier`).
    pub const ALL: [Easing; 32] = [
        Easing::Linear,
        Easing::InQuad,
        Easing::OutQuad,
        Easing::InOutQuad,
        Easing::InCubic,
        Easing::OutCubic,
        Easing::InOutCubic,
        Easing::InQuart,
        Easing::OutQuart,
        Easing::InOutQuart,
        Easing::InQuint,
        Easing::OutQuint,
        Easing::InOutQuint,
        Easing::InSine,
        Easing::OutSine,
        Easing::InOutSine,
        Easing::Cosine,
        Easing::InExpo,
        Easing::OutExpo,
        Easing::InOutExpo,
        Easing::InCirc,
        Easing::OutCirc,
        Easing::InOutCirc,
        Easing::InElastic,
        Easing::OutElastic,
        Easing::InOutElastic,
        Easing::InBack,
        Easing::OutBack,
        Easing::InOutBack,
        Easing::InBounce,
        Easing::OutBounce,
        Easing::InOutBounce,
    ];

    /// Evaluate the easing curve for progress `t` in `0.0..=1.0`.
    /// Endpoints are exact: `ease(0) == 0` and `ease(1) == 1`.
    pub fn ease(self, t: f64) -> f64 {
        if t <= 0.0 {
            return 0.0;
        }
        if t >= 1.0 {
            return 1.0;
        }
        match self {
            Easing::Linear => t,
            Easing::InQuad => t * t,
            Easing::OutQuad => 1.0 - (1.0 - t) * (1.0 - t),
            Easing::InOutQuad => {
                if t < 0.5 {
                    2.0 * t * t
                } else {
                    1.0 - (-2.0 * t + 2.0).powi(2) / 2.0
                }
            }
            Easing::InCubic => t * t * t,
            Easing::OutCubic => 1.0 - (1.0 - t).powi(3),
            Easing::InOutCubic => {
                if t < 0.5 {
                    4.0 * t * t * t
                } else {
                    1.0 - (-2.0 * t + 2.0).powi(3) / 2.0
                }
            }
            Easing::InQuart => t.powi(4),
            Easing::OutQuart => 1.0 - (1.0 - t).powi(4),
            Easing::InOutQuart => {
                if t < 0.5 {
                    8.0 * t.powi(4)
                } else {
                    1.0 - (-2.0 * t + 2.0).powi(4) / 2.0
                }
            }
            Easing::InQuint => t.powi(5),
            Easing::OutQuint => 1.0 - (1.0 - t).powi(5),
            Easing::InOutQuint => {
                if t < 0.5 {
                    16.0 * t.powi(5)
                } else {
                    1.0 - (-2.0 * t + 2.0).powi(5) / 2.0
                }
            }
            Easing::InSine => 1.0 - (t * std::f64::consts::FRAC_PI_2).cos(),
            Easing::OutSine => (t * std::f64::consts::FRAC_PI_2).sin(),
            Easing::InOutSine | Easing::Cosine => {
                -(std::f64::consts::PI * t).cos() / 2.0 + 0.5
            }
            Easing::InExpo => 2.0f64.powf(10.0 * t - 10.0),
            Easing::OutExpo => 1.0 - 2.0f64.powf(-10.0 * t),
            Easing::InOutExpo => {
                if t < 0.5 {
                    2.0f64.powf(20.0 * t - 10.0) / 2.0
                } else {
                    (2.0 - 2.0f64.powf(-20.0 * t + 10.0)) / 2.0
                }
            }
            Easing::InCirc => 1.0 - (1.0 - t * t).sqrt(),
            Easing::OutCirc => (1.0 - (t - 1.0) * (t - 1.0)).sqrt(),
            Easing::InOutCirc => {
                if t < 0.5 {
                    (1.0 - (1.0 - (2.0 * t).powi(2)).sqrt()) / 2.0
                } else {
                    ((1.0 - (-2.0 * t + 2.0).powi(2)).sqrt() + 1.0) / 2.0
                }
            }
            Easing::InElastic => {
                let c4 = 2.0 * std::f64::consts::PI / 3.0;
                -(2.0f64.powf(10.0 * t - 10.0)) * ((t * 10.0 - 10.75) * c4).sin()
            }
            Easing::OutElastic => {
                let c4 = 2.0 * std::f64::consts::PI / 3.0;
                2.0f64.powf(-10.0 * t) * ((t * 10.0 - 0.75) * c4).sin() + 1.0
            }
            Easing::InOutElastic => {
                let c5 = 2.0 * std::f64::consts::PI / 4.5;
                if t < 0.5 {
                    -(2.0f64.powf(20.0 * t - 10.0)
                        * ((20.0 * t - 11.125) * c5).sin())
                        / 2.0
                } else {
                    (2.0f64.powf(-20.0 * t + 10.0)
                        * ((20.0 * t - 11.125) * c5).sin())
                        / 2.0
                        + 1.0
                }
            }
            Easing::InBack => {
                let c1 = 1.70158;
                let c3 = c1 + 1.0;
                c3 * t * t * t - c1 * t * t
            }
            Easing::OutBack => {
                let c1 = 1.70158;
                let c3 = c1 + 1.0;
                1.0 + c3 * (t - 1.0).powi(3) + c1 * (t - 1.0).powi(2)
            }
            Easing::InOutBack => {
                let c1 = 1.70158;
                let c2 = c1 * 1.525;
                if t < 0.5 {
                    ((2.0 * t).powi(2) * ((c2 + 1.0) * 2.0 * t - c2)) / 2.0
                } else {
                    ((2.0 * t - 2.0).powi(2) * ((c2 + 1.0) * (t * 2.0 - 2.0) + c2) + 2.0)
                        / 2.0
                }
            }
            Easing::InBounce => 1.0 - bounce_out(1.0 - t),
            Easing::OutBounce => bounce_out(t),
            Easing::InOutBounce => {
                if t < 0.5 {
                    (1.0 - bounce_out(1.0 - 2.0 * t)) / 2.0
                } else {
                    (1.0 + bounce_out(2.0 * t - 1.0)) / 2.0
                }
            }
            Easing::CubicBezier { x1, y1, x2, y2 } => {
                cubic_bezier(t, x1 as f64, y1 as f64, x2 as f64, y2 as f64)
            }
        }
    }

    /// Interpolate between two scalar values using this easing.
    pub fn interpolate_f64(self, from: f64, to: f64, t: f64) -> f64 {
        from + (to - from) * self.ease(t)
    }

    /// Interpolate between two colors using this easing.
    pub fn interpolate_color(self, from: Color, to: Color, t: f64) -> Color {
        Color::interpolate(from, to, self.ease(t) as f32)
    }
}

fn bounce_out(t: f64) -> f64 {
    let n1 = 7.5625;
    let d1 = 2.75;
    if t < 1.0 / d1 {
        n1 * t * t
    } else if t < 2.0 / d1 {
        let t = t - 1.5 / d1;
        n1 * t * t + 0.75
    } else if t < 2.5 / d1 {
        let t = t - 2.25 / d1;
        n1 * t * t + 0.9375
    } else {
        let t = t - 2.625 / d1;
        n1 * t * t + 0.984375
    }
}

fn cubic_bezier(t: f64, x1: f64, y1: f64, x2: f64, y2: f64) -> f64 {
    let x1 = x1.clamp(0.0, 1.0);
    let x2 = x2.clamp(0.0, 1.0);
    let sample_x = |u: f64| {
        3.0 * (1.0 - u).powi(2) * u * x1 + 3.0 * (1.0 - u) * u * u * x2 + u * u * u
    };
    let sample_y = |u: f64| {
        3.0 * (1.0 - u).powi(2) * u * y1 + 3.0 * (1.0 - u) * u * u * y2 + u * u * u
    };
    let mut lo = 0.0f64;
    let mut hi = 1.0f64;
    for _ in 0..40 {
        let mid = (lo + hi) * 0.5;
        if sample_x(mid) < t {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    sample_y((lo + hi) * 0.5)
}

// ----------------------------------------------------------------------
// Property sinks
// ----------------------------------------------------------------------

/// Target used by [`AnimationEngine::tick`] to read initial values and apply
/// animated values.
pub trait PropertySink {
    fn get_property(&self, item: ItemId, property: &str) -> Option<QuickValue>;
    fn set_property(&mut self, item: ItemId, property: &str, value: QuickValue);
}

impl PropertySink for ItemArena {
    fn get_property(&self, item: ItemId, property: &str) -> Option<QuickValue> {
        ItemArena::property(self, item, property)
    }

    fn set_property(&mut self, item: ItemId, property: &str, value: QuickValue) {
        ItemArena::set_property(self, item, property, value);
    }
}

/// In-memory property sink for headless tests and bridge adapters.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MemorySink {
    values: BTreeMap<(ItemId, String), QuickValue>,
}

impl MemorySink {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set(&mut self, item: ItemId, property: impl Into<String>, value: QuickValue) {
        self.values.insert((item, property.into()), value);
    }

    pub fn get(&self, item: ItemId, property: &str) -> Option<&QuickValue> {
        self.values.get(&(item, property.to_string()))
    }

    pub fn entries(&self) -> impl Iterator<Item = ((ItemId, String), &QuickValue)> {
        self.values.iter().map(|(k, v)| (k.clone(), v))
    }
}

impl PropertySink for MemorySink {
    fn get_property(&self, item: ItemId, property: &str) -> Option<QuickValue> {
        self.get(item, property).cloned()
    }

    fn set_property(&mut self, item: ItemId, property: &str, value: QuickValue) {
        self.set(item, property, value);
    }
}

// ----------------------------------------------------------------------
// Animations
// ----------------------------------------------------------------------

/// Stable identifier of an animation node in an [`AnimationEngine`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AnimationId(pub usize);

/// How many times an animation (or animation group) runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoopMode {
    Count(u32),
    Infinite,
}

impl Default for LoopMode {
    fn default() -> Self {
        LoopMode::Count(1)
    }
}

impl LoopMode {
    pub fn finite_count(self) -> Option<u32> {
        match self {
            LoopMode::Count(n) => Some(n),
            LoopMode::Infinite => None,
        }
    }
}

#[derive(Clone, Debug)]
enum AnimKind {
    Number {
        from: Option<f64>,
        to: f64,
    },
    Color {
        from: Option<Color>,
        to: Color,
    },
    Property {
        from: Option<QuickValue>,
        to: QuickValue,
    },
    Sequential {
        children: Vec<AnimationId>,
    },
    Parallel {
        children: Vec<AnimationId>,
    },
    Pause,
}

#[derive(Clone, Debug)]
struct AnimSpec {
    kind: AnimKind,
    target: Option<ItemId>,
    property: String,
    duration_ms: f64,
    easing: Easing,
    loops: LoopMode,
}

#[derive(Clone, Debug, Default)]
struct RunState {
    elapsed_ms: f64,
    paused: bool,
    finished: bool,
    captured: BTreeMap<AnimationId, QuickValue>,
}

/// Configuration for a `Behavior on <property>` animation.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BehaviorConfig {
    pub duration_ms: f64,
    pub easing: Easing,
}

impl Default for BehaviorConfig {
    fn default() -> Self {
        Self {
            duration_ms: 250.0,
            easing: Easing::Linear,
        }
    }
}

#[derive(Clone, Debug)]
struct BehaviorRun {
    item: ItemId,
    property: String,
    from: QuickValue,
    to: QuickValue,
    elapsed_ms: f64,
    duration_ms: f64,
    easing: Easing,
}

/// One value applied during a tick.
#[derive(Clone, Debug, PartialEq)]
pub struct AppliedValue {
    /// `Some(id)` for a regular animation, `None` for a `Behavior` run.
    pub animation: Option<AnimationId>,
    pub target: ItemId,
    pub property: String,
    pub value: QuickValue,
}

/// Result of [`AnimationEngine::tick`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AnimationTick {
    pub applied: Vec<AppliedValue>,
    pub finished: Vec<AnimationId>,
    pub behavior_finished: Vec<(ItemId, String)>,
}

/// Deterministic animation engine.
#[derive(Clone, Debug, Default)]
pub struct AnimationEngine {
    specs: Vec<AnimSpec>,
    runs: Vec<Option<RunState>>,
    behaviors: BTreeMap<(ItemId, String), BehaviorConfig>,
    behavior_runs: Vec<BehaviorRun>,
}

impl AnimationEngine {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn animation_count(&self) -> usize {
        self.specs.len()
    }

    fn add_spec(
        &mut self,
        kind: AnimKind,
        target: Option<ItemId>,
        property: String,
        duration_ms: f64,
    ) -> AnimationId {
        let id = AnimationId(self.specs.len());
        self.specs.push(AnimSpec {
            kind,
            target,
            property,
            duration_ms: duration_ms.max(0.0),
            easing: Easing::Linear,
            loops: LoopMode::Count(1),
        });
        self.runs.push(None);
        id
    }

    pub fn add_number(
        &mut self,
        target: ItemId,
        property: impl Into<String>,
        from: Option<f64>,
        to: f64,
        duration_ms: f64,
    ) -> AnimationId {
        self.add_spec(
            AnimKind::Number { from, to },
            Some(target),
            property.into(),
            duration_ms,
        )
    }

    pub fn add_color(
        &mut self,
        target: ItemId,
        property: impl Into<String>,
        from: Option<Color>,
        to: Color,
        duration_ms: f64,
    ) -> AnimationId {
        self.add_spec(
            AnimKind::Color { from, to },
            Some(target),
            property.into(),
            duration_ms,
        )
    }

    pub fn add_property(
        &mut self,
        target: ItemId,
        property: impl Into<String>,
        from: Option<QuickValue>,
        to: QuickValue,
        duration_ms: f64,
    ) -> AnimationId {
        self.add_spec(
            AnimKind::Property { from, to },
            Some(target),
            property.into(),
            duration_ms,
        )
    }

    pub fn add_pause(&mut self, duration_ms: f64) -> AnimationId {
        self.add_spec(AnimKind::Pause, None, String::new(), duration_ms)
    }

    pub fn add_sequential(&mut self, children: Vec<AnimationId>) -> AnimationId {
        self.add_spec(
            AnimKind::Sequential { children },
            None,
            String::new(),
            0.0,
        )
    }

    pub fn add_parallel(&mut self, children: Vec<AnimationId>) -> AnimationId {
        self.add_spec(
            AnimKind::Parallel { children },
            None,
            String::new(),
            0.0,
        )
    }

    pub fn animation_exists(&self, id: AnimationId) -> bool {
        id.0 < self.specs.len()
    }

    pub fn target(&self, id: AnimationId) -> Option<ItemId> {
        self.specs.get(id.0).and_then(|s| s.target)
    }

    pub fn property(&self, id: AnimationId) -> Option<&str> {
        self.specs.get(id.0).map(|s| s.property.as_str())
    }

    pub fn duration(&self, id: AnimationId) -> Option<f64> {
        self.specs.get(id.0).map(|s| s.duration_ms)
    }

    pub fn set_duration(&mut self, id: AnimationId, duration_ms: f64) -> bool {
        if let Some(spec) = self.specs.get_mut(id.0) {
            spec.duration_ms = duration_ms.max(0.0);
            true
        } else {
            false
        }
    }

    pub fn easing(&self, id: AnimationId) -> Option<Easing> {
        self.specs.get(id.0).map(|s| s.easing)
    }

    pub fn set_easing(&mut self, id: AnimationId, easing: Easing) -> bool {
        if let Some(spec) = self.specs.get_mut(id.0) {
            spec.easing = easing;
            true
        } else {
            false
        }
    }

    pub fn loops(&self, id: AnimationId) -> Option<LoopMode> {
        self.specs.get(id.0).map(|s| s.loops)
    }

    pub fn set_loops(&mut self, id: AnimationId, loops: LoopMode) -> bool {
        if let Some(spec) = self.specs.get_mut(id.0) {
            spec.loops = loops;
            true
        } else {
            false
        }
    }

    /// QML-style `loops` setter: `-1` is infinite, positive values repeat;
    /// zero is treated as one play.
    pub fn set_loop_count(&mut self, id: AnimationId, loops: i32) -> bool {
        let mode = if loops < 0 {
            LoopMode::Infinite
        } else {
            LoopMode::Count(loops.max(1) as u32)
        };
        self.set_loops(id, mode)
    }

    pub fn set_number_range(&mut self, id: AnimationId, from: Option<f64>, to: f64) -> bool {
        if let Some(spec) = self.specs.get_mut(id.0) {
            if let AnimKind::Number { from: f, to: t } = &mut spec.kind {
                *f = from;
                *t = to;
                return true;
            }
        }
        false
    }

    pub fn set_color_range(&mut self, id: AnimationId, from: Option<Color>, to: Color) -> bool {
        if let Some(spec) = self.specs.get_mut(id.0) {
            if let AnimKind::Color { from: f, to: t } = &mut spec.kind {
                *f = from;
                *t = to;
                return true;
            }
        }
        false
    }

    pub fn set_property_values(
        &mut self,
        id: AnimationId,
        from: Option<QuickValue>,
        to: QuickValue,
    ) -> bool {
        if let Some(spec) = self.specs.get_mut(id.0) {
            if let AnimKind::Property { from: f, to: t } = &mut spec.kind {
                *f = from;
                *t = to;
                return true;
            }
        }
        false
    }

    pub fn intrinsic_duration(&self, id: AnimationId) -> f64 {
        if id.0 >= self.specs.len() {
            return 0.0;
        }
        intrinsic_duration(&self.specs, id)
    }

    /// Total duration including the node's own loop count (`inf` for infinite).
    pub fn total_duration(&self, id: AnimationId) -> f64 {
        if id.0 >= self.specs.len() {
            return 0.0;
        }
        effective_total(&self.specs, id)
    }

    // --- run control ---

    /// Start (or restart) an animation.
    pub fn start(&mut self, id: AnimationId) -> bool {
        if id.0 >= self.specs.len() {
            return false;
        }
        self.runs[id.0] = Some(RunState::default());
        true
    }

    pub fn stop(&mut self, id: AnimationId) -> bool {
        if let Some(slot) = self.runs.get_mut(id.0) {
            let was = slot.is_some();
            *slot = None;
            was
        } else {
            false
        }
    }

    pub fn is_running(&self, id: AnimationId) -> bool {
        self.runs
            .get(id.0)
            .and_then(|r| r.as_ref())
            .is_some_and(|r| !r.finished)
    }

    pub fn is_finished(&self, id: AnimationId) -> bool {
        self.runs
            .get(id.0)
            .and_then(|r| r.as_ref())
            .is_some_and(|r| r.finished)
    }

    pub fn is_paused(&self, id: AnimationId) -> bool {
        self.runs
            .get(id.0)
            .and_then(|r| r.as_ref())
            .is_some_and(|r| r.paused)
    }

    pub fn set_paused(&mut self, id: AnimationId, paused: bool) -> bool {
        if let Some(Some(run)) = self.runs.get_mut(id.0) {
            run.paused = paused;
            true
        } else {
            false
        }
    }

    pub fn pause(&mut self, id: AnimationId) -> bool {
        self.set_paused(id, true)
    }

    pub fn resume(&mut self, id: AnimationId) -> bool {
        self.set_paused(id, false)
    }

    pub fn running_count(&self) -> usize {
        self.runs
            .iter()
            .filter(|r| r.as_ref().is_some_and(|run| !run.finished))
            .count()
    }

    /// Top-level progress in `0.0..=1.0` (infinite animations report the
    /// progress within the current iteration).
    pub fn progress(&self, id: AnimationId) -> Option<f64> {
        let run = self.runs.get(id.0)?.as_ref()?;
        let total = effective_total(&self.specs, id);
        if !total.is_finite() {
            let intrinsic = intrinsic_duration(&self.specs, id);
            if intrinsic <= 0.0 {
                Some(1.0)
            } else {
                Some((run.elapsed_ms % intrinsic) / intrinsic)
            }
        } else if total <= 0.0 {
            Some(1.0)
        } else {
            Some((run.elapsed_ms / total).clamp(0.0, 1.0))
        }
    }

    // --- behaviors ---

    pub fn add_behavior(&mut self, item: ItemId, property: impl Into<String>, config: BehaviorConfig) {
        self.behaviors
            .insert((item, property.into()), config);
    }

    pub fn remove_behavior(&mut self, item: ItemId, property: &str) -> bool {
        self.behaviors.remove(&(item, property.to_string())).is_some()
    }

    pub fn behavior(&self, item: ItemId, property: &str) -> Option<BehaviorConfig> {
        self.behaviors.get(&(item, property.to_string())).copied()
    }

    /// Set a property through its `Behavior on` (if any). Returns `true` when
    /// a behavior animation was started, `false` when the value was written
    /// immediately.
    pub fn set_property_with_behavior<S: PropertySink + ?Sized>(
        &mut self,
        sink: &mut S,
        item: ItemId,
        property: &str,
        value: QuickValue,
    ) -> bool {
        let Some(config) = self.behavior(item, property) else {
            sink.set_property(item, property, value);
            return false;
        };
        let current = sink
            .get_property(item, property)
            .unwrap_or_else(|| value.clone());
        if config.duration_ms <= 0.0 {
            sink.set_property(item, property, value);
            return true;
        }
        self.start_behavior_run(item, property, current, value, config);
        true
    }

    /// Notify the engine of an external property change (e.g. a binding
    /// evaluation) with old and new values. When a behavior exists, an
    /// animation is started and `true` is returned; the caller should avoid
    /// writing the final value immediately.
    pub fn notify_property_change(
        &mut self,
        item: ItemId,
        property: &str,
        old: QuickValue,
        new: QuickValue,
    ) -> bool {
        let Some(config) = self.behavior(item, property) else {
            return false;
        };
        if config.duration_ms <= 0.0 {
            return false;
        }
        self.start_behavior_run(item, property, old, new, config);
        true
    }

    fn start_behavior_run(
        &mut self,
        item: ItemId,
        property: &str,
        from: QuickValue,
        to: QuickValue,
        config: BehaviorConfig,
    ) {
        self.behavior_runs
            .retain(|r| !(r.item == item && r.property == property));
        self.behavior_runs.push(BehaviorRun {
            item,
            property: property.to_string(),
            from,
            to,
            elapsed_ms: 0.0,
            duration_ms: config.duration_ms,
            easing: config.easing,
        });
    }

    pub fn active_behavior_count(&self) -> usize {
        self.behavior_runs.len()
    }

    // --- frame clock ---

    /// Advance running animations and behaviors by `dt_ms`, applying values
    /// through `sink`.
    pub fn tick<S: PropertySink>(
        &mut self,
        sink: &mut S,
        dt_ms: f64,
    ) -> AnimationTick {
        let dt = if dt_ms.is_finite() && dt_ms > 0.0 {
            dt_ms
        } else {
            0.0
        };
        let mut result = AnimationTick::default();
        let specs = &self.specs;
        let mut runs = std::mem::take(&mut self.runs);

        for idx in 0..specs.len() {
            let Some(run) = runs[idx].as_mut() else {
                continue;
            };
            if run.finished || run.paused {
                continue;
            }
            run.elapsed_ms += dt;
            let total = effective_total(specs, AnimationId(idx));
            let finished = if total.is_finite() && run.elapsed_ms >= total {
                run.elapsed_ms = total;
                true
            } else {
                false
            };
            let elapsed = run.elapsed_ms;
            let captured = &mut run.captured;
            evaluate(
                specs,
                AnimationId(idx),
                elapsed,
                sink,
                captured,
                &mut result,
            );
            if finished {
                run.finished = true;
                result.finished.push(AnimationId(idx));
            }
        }
        self.runs = runs;

        // Behaviors.
        let mut behavior_runs = std::mem::take(&mut self.behavior_runs);
        let mut remaining = Vec::new();
        for mut run in behavior_runs.drain(..) {
            run.elapsed_ms += dt;
            let finished = run.duration_ms <= 0.0 || run.elapsed_ms >= run.duration_ms;
            let progress = if run.duration_ms <= 0.0 {
                1.0
            } else {
                (run.elapsed_ms / run.duration_ms).clamp(0.0, 1.0)
            };
            let value = if progress >= 1.0 {
                run.to.clone()
            } else {
                QuickValue::interpolate(&run.from, &run.to, run.easing.ease(progress))
            };
            sink.set_property(run.item, &run.property, value.clone());
            result.applied.push(AppliedValue {
                animation: None,
                target: run.item,
                property: run.property.clone(),
                value,
            });
            if finished {
                result.behavior_finished.push((run.item, run.property.clone()));
            } else {
                remaining.push(run);
            }
        }
        self.behavior_runs = remaining;

        result
    }
}

fn intrinsic_duration(specs: &[AnimSpec], id: AnimationId) -> f64 {
    let Some(spec) = specs.get(id.0) else {
        return 0.0;
    };
    match &spec.kind {
        AnimKind::Number { .. }
        | AnimKind::Color { .. }
        | AnimKind::Property { .. }
        | AnimKind::Pause => spec.duration_ms.max(0.0),
        AnimKind::Sequential { children } => {
            let mut total = 0.0;
            for &child in children {
                let d = effective_total(specs, child);
                if d.is_infinite() {
                    return f64::INFINITY;
                }
                total += d;
            }
            total
        }
        AnimKind::Parallel { children } => children
            .iter()
            .map(|&child| effective_total(specs, child))
            .fold(0.0f64, f64::max),
    }
}

fn effective_total(specs: &[AnimSpec], id: AnimationId) -> f64 {
    let Some(spec) = specs.get(id.0) else {
        return 0.0;
    };
    let intrinsic = intrinsic_duration(specs, id);
    if intrinsic.is_infinite() {
        return f64::INFINITY;
    }
    match spec.loops {
        LoopMode::Infinite => f64::INFINITY,
        LoopMode::Count(n) => intrinsic * n as f64,
    }
}

fn apply_leaf(
    spec: &AnimSpec,
    sink: &mut dyn PropertySink,
    value: QuickValue,
    animation: AnimationId,
    result: &mut AnimationTick,
) {
    let (Some(target), _) = (spec.target, ()) else {
        return;
    };
    if spec.property.is_empty() {
        return;
    }
    sink.set_property(target, &spec.property, value.clone());
    result.applied.push(AppliedValue {
        animation: Some(animation),
        target,
        property: spec.property.clone(),
        value,
    });
}

fn evaluate(
    specs: &[AnimSpec],
    id: AnimationId,
    time_ms: f64,
    sink: &mut dyn PropertySink,
    captured: &mut BTreeMap<AnimationId, QuickValue>,
    result: &mut AnimationTick,
) {
    let Some(spec) = specs.get(id.0) else {
        return;
    };
    let intrinsic = intrinsic_duration(specs, id);
    let total = effective_total(specs, id);
    let cycle_t = if intrinsic <= 0.0 {
        0.0
    } else {
        match spec.loops {
            LoopMode::Infinite => time_ms.rem_euclid(intrinsic),
            LoopMode::Count(_) => {
                if total > 0.0 && time_ms >= total {
                    intrinsic
                } else {
                    time_ms.rem_euclid(intrinsic)
                }
            }
        }
    };
    match &spec.kind {
        AnimKind::Number { from, to } => {
            let progress = if intrinsic <= 0.0 {
                1.0
            } else {
                (cycle_t / intrinsic).clamp(0.0, 1.0)
            };
            let eased = spec.easing.ease(progress);
            let start = match from {
                Some(v) => *v,
                None => {
                    let entry = captured.entry(id).or_insert_with(|| {
                        spec.target
                            .and_then(|t| sink.get_property(t, &spec.property))
                            .and_then(|v| v.as_f64().map(QuickValue::Number))
                            .unwrap_or(QuickValue::Number(0.0))
                    });
                    entry.as_f64().unwrap_or(0.0)
                }
            };
            let value = if progress >= 1.0 {
                *to
            } else {
                start + (*to - start) * eased
            };
            apply_leaf(spec, sink, QuickValue::Number(value), id, result);
        }
        AnimKind::Color { from, to } => {
            let progress = if intrinsic <= 0.0 {
                1.0
            } else {
                (cycle_t / intrinsic).clamp(0.0, 1.0)
            };
            let eased = spec.easing.ease(progress) as f32;
            let start = match from {
                Some(c) => *c,
                None => {
                    let entry = captured.entry(id).or_insert_with(|| {
                        spec.target
                            .and_then(|t| sink.get_property(t, &spec.property))
                            .and_then(|v| v.as_color())
                            .map(QuickValue::Color)
                            .unwrap_or(QuickValue::Color(Color::BLACK))
                    });
                    entry.as_color().unwrap_or(Color::BLACK)
                }
            };
            let value = if progress >= 1.0 {
                *to
            } else {
                Color::interpolate(start, *to, eased)
            };
            apply_leaf(spec, sink, QuickValue::Color(value), id, result);
        }
        AnimKind::Property { from, to } => {
            let progress = if intrinsic <= 0.0 {
                1.0
            } else {
                (cycle_t / intrinsic).clamp(0.0, 1.0)
            };
            let eased = spec.easing.ease(progress);
            let start = match from {
                Some(v) => v.clone(),
                None => captured
                    .entry(id)
                    .or_insert_with(|| {
                        spec.target
                            .and_then(|t| sink.get_property(t, &spec.property))
                            .unwrap_or(QuickValue::Null)
                    })
                    .clone(),
            };
            let value = if progress >= 1.0 {
                to.clone()
            } else {
                QuickValue::interpolate(&start, to, eased)
            };
            apply_leaf(spec, sink, value, id, result);
        }
        AnimKind::Pause => {}
        AnimKind::Sequential { children } => {
            if children.is_empty() {
                return;
            }
            let mut remaining = cycle_t;
            for (idx, &child) in children.iter().enumerate() {
                let child_total = effective_total(specs, child);
                let is_last = idx + 1 == children.len();
                if child_total.is_infinite() {
                    evaluate(specs, child, remaining, sink, captured, result);
                    return;
                }
                if remaining >= child_total {
                    // Apply the completed child's end value even when a large
                    // tick skipped past its boundary, then continue.
                    evaluate(specs, child, child_total, sink, captured, result);
                    remaining -= child_total;
                    if is_last {
                        return;
                    }
                } else {
                    evaluate(specs, child, remaining, sink, captured, result);
                    return;
                }
            }
        }
        AnimKind::Parallel { children } => {
            for &child in children {
                evaluate(specs, child, cycle_t, sink, captured, result);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn easing_endpoints_and_known_values() {
        for easing in Easing::ALL {
            assert_eq!(easing.ease(0.0), 0.0, "{easing:?}");
            assert_eq!(easing.ease(1.0), 1.0, "{easing:?}");
            let mid = easing.ease(0.5);
            assert!(mid.is_finite(), "{easing:?} midpoint not finite");
        }
        assert!((Easing::InQuad.ease(0.5) - 0.25).abs() < 1e-9);
        assert!((Easing::OutQuad.ease(0.5) - 0.75).abs() < 1e-9);
        assert!((Easing::InOutQuad.ease(0.5) - 0.5).abs() < 1e-9);
        assert!((Easing::InCubic.ease(0.5) - 0.125).abs() < 1e-9);
        assert!((Easing::OutCubic.ease(0.5) - 0.875).abs() < 1e-9);
        assert!((Easing::InSine.ease(0.5) - (1.0 - (std::f64::consts::FRAC_PI_4).cos())).abs() < 1e-9);
        assert!((Easing::Cosine.ease(0.5) - 0.5).abs() < 1e-9);
        // Symmetry Out(t) == 1 - In(1-t).
        for (inn, out) in [
            (Easing::InQuad, Easing::OutQuad),
            (Easing::InCubic, Easing::OutCubic),
            (Easing::InQuart, Easing::OutQuart),
            (Easing::InQuint, Easing::OutQuint),
            (Easing::InSine, Easing::OutSine),
            (Easing::InExpo, Easing::OutExpo),
            (Easing::InCirc, Easing::OutCirc),
            (Easing::InElastic, Easing::OutElastic),
            (Easing::InBack, Easing::OutBack),
            (Easing::InBounce, Easing::OutBounce),
        ] {
            for step in 0..=20 {
                let t = step as f64 / 20.0;
                assert!(
                    (out.ease(t) - (1.0 - inn.ease(1.0 - t))).abs() < 1e-6,
                    "{inn:?}/{out:?} at {t}"
                );
            }
        }
        // Back and elastic overshoot.
        assert!(Easing::OutBack.ease(0.7) > 1.0);
        assert!(Easing::OutElastic.ease(0.2) > 1.0);
        assert!(Easing::InBack.ease(0.3) < 0.0);
        assert_eq!(Easing::from_name("InOutCubic"), Some(Easing::InOutCubic));
        assert_eq!(Easing::from_name("Nope"), None);
    }

    #[test]
    fn cubic_bezier_reproduces_linear_and_ease_in_out() {
        let linear = Easing::CubicBezier {
            x1: 0.25,
            y1: 0.25,
            x2: 0.75,
            y2: 0.75,
        };
        for step in 0..=10 {
            let t = step as f64 / 10.0;
            assert!((linear.ease(t) - t).abs() < 0.01);
        }
        let ease_in_out = Easing::CubicBezier {
            x1: 0.42,
            y1: 0.0,
            x2: 0.58,
            y2: 1.0,
        };
        assert!(ease_in_out.ease(0.2) < 0.2);
        assert!(ease_in_out.ease(0.8) > 0.8);
    }

    #[test]
    fn number_animation_steps_and_finishes() {
        let mut arena = ItemArena::new();
        let item = arena.create(None, "Rectangle");
        let mut engine = AnimationEngine::new();
        let anim = engine.add_number(item, "opacity", Some(0.0), 1.0, 1000.0);
        assert!(engine.start(anim));
        assert!(engine.is_running(anim));
        let tick = engine.tick(&mut arena, 250.0);
        assert_eq!(tick.applied.len(), 1);
        assert!((arena.property(item, "opacity").unwrap().as_f64().unwrap() - 0.25).abs() < 1e-9);
        engine.set_easing(anim, Easing::InQuad);
        // elapsed 250 -> progress 250/1000 = .25; InQuad(.25)=.0625
        let _ = engine.tick(&mut arena, 0.0);
        assert!((arena.property(item, "opacity").unwrap().as_f64().unwrap() - 0.0625).abs() < 1e-9);
        let _ = engine.tick(&mut arena, 750.0);
        assert!((arena.property(item, "opacity").unwrap().as_f64().unwrap() - 1.0).abs() < 1e-9);
        assert!(engine.is_finished(anim));
        assert!(!engine.is_running(anim));
        let tick = engine.tick(&mut arena, 100.0);
        assert!(tick.applied.is_empty());
    }

    #[test]
    fn from_is_captured_from_sink_when_omitted() {
        let mut arena = ItemArena::new();
        let item = arena.create(None, "Rectangle");
        arena.set_property(item, "x", QuickValue::Number(10.0));
        let mut engine = AnimationEngine::new();
        let anim = engine.add_number(item, "x", None, 30.0, 100.0);
        engine.start(anim);
        let _ = engine.tick(&mut arena, 50.0);
        assert!((arena.property(item, "x").unwrap().as_f64().unwrap() - 20.0).abs() < 1e-9);
        let _ = engine.tick(&mut arena, 50.0);
        assert!((arena.property(item, "x").unwrap().as_f64().unwrap() - 30.0).abs() < 1e-9);
    }

    #[test]
    fn color_and_property_animations_interpolate() {
        let mut sink = MemorySink::new();
        let item = ItemId(1);
        sink.set(item, "color", QuickValue::Color(Color::rgb(0.0, 0.0, 0.0)));
        let mut engine = AnimationEngine::new();
        let color = engine.add_color(item, "color", None, Color::rgb(1.0, 0.0, 0.0), 100.0);
        let arr = engine.add_property(
            item,
            "pos",
            Some(QuickValue::Array(vec![QuickValue::Number(0.0), QuickValue::Number(0.0)])),
            QuickValue::Array(vec![QuickValue::Number(10.0), QuickValue::Number(20.0)]),
            100.0,
        );
        engine.start(color);
        engine.start(arr);
        let _ = engine.tick(&mut sink, 50.0);
        assert_eq!(sink.get(item, "color"), Some(&QuickValue::Color(Color::rgb(0.5, 0.0, 0.0))));
        let pos = sink.get(item, "pos").unwrap().as_array().unwrap();
        assert_eq!(pos[0], QuickValue::Number(5.0));
        assert_eq!(pos[1], QuickValue::Number(10.0));
        let _ = engine.tick(&mut sink, 50.0);
        assert_eq!(sink.get(item, "color"), Some(&QuickValue::Color(Color::rgb(1.0, 0.0, 0.0))));
    }

    #[test]
    fn sequential_parallel_and_pause() {
        let mut sink = MemorySink::new();
        let item = ItemId(2);
        sink.set(item, "a", QuickValue::Number(0.0));
        sink.set(item, "b", QuickValue::Number(0.0));
        let mut engine = AnimationEngine::new();
        let a = engine.add_number(item, "a", Some(0.0), 10.0, 100.0);
        let wait = engine.add_pause(100.0);
        let b = engine.add_number(item, "b", Some(0.0), 5.0, 100.0);
        let seq = engine.add_sequential(vec![a, wait, b]);
        assert_eq!(engine.total_duration(seq), 300.0);
        engine.start(seq);
        let _ = engine.tick(&mut sink, 50.0);
        assert_eq!(sink.get(item, "a"), Some(&QuickValue::Number(5.0)));
        assert_eq!(sink.get(item, "b"), Some(&QuickValue::Number(0.0)));
        let _ = engine.tick(&mut sink, 100.0); // t=150 in pause
        assert_eq!(sink.get(item, "a"), Some(&QuickValue::Number(10.0)));
        assert_eq!(sink.get(item, "b"), Some(&QuickValue::Number(0.0)));
        let _ = engine.tick(&mut sink, 100.0); // t=250 in b (50%)
        assert_eq!(sink.get(item, "b"), Some(&QuickValue::Number(2.5)));
        let tick = engine.tick(&mut sink, 50.0);
        assert_eq!(sink.get(item, "b"), Some(&QuickValue::Number(5.0)));
        assert!(tick.finished.contains(&seq));

        // Parallel runs both halves independently.
        let mut sink2 = MemorySink::new();
        sink2.set(item, "a", QuickValue::Number(0.0));
        sink2.set(item, "b", QuickValue::Number(0.0));
        let c = engine.add_number(item, "a", Some(0.0), 10.0, 100.0);
        let d = engine.add_number(item, "b", Some(0.0), 20.0, 200.0);
        let par = engine.add_parallel(vec![c, d]);
        assert_eq!(engine.total_duration(par), 200.0);
        engine.start(par);
        let _ = engine.tick(&mut sink2, 100.0);
        assert_eq!(sink2.get(item, "a"), Some(&QuickValue::Number(10.0)));
        assert_eq!(sink2.get(item, "b"), Some(&QuickValue::Number(10.0)));
        let _ = engine.tick(&mut sink2, 100.0);
        assert_eq!(sink2.get(item, "b"), Some(&QuickValue::Number(20.0)));
    }

    #[test]
    fn loops_finite_and_infinite_and_pause_resume() {
        let mut sink = MemorySink::new();
        let item = ItemId(3);
        sink.set(item, "v", QuickValue::Number(0.0));
        let mut engine = AnimationEngine::new();
        let anim = engine.add_number(item, "v", Some(0.0), 1.0, 100.0);
        engine.set_loop_count(anim, 2);
        engine.start(anim);
        let _ = engine.tick(&mut sink, 50.0);
        assert_eq!(sink.get(item, "v"), Some(&QuickValue::Number(0.5)));
        // End of first loop -> back to start value.
        let _ = engine.tick(&mut sink, 50.0);
        assert_eq!(sink.get(item, "v"), Some(&QuickValue::Number(0.0)));
        let _ = engine.tick(&mut sink, 100.0);
        assert_eq!(sink.get(item, "v"), Some(&QuickValue::Number(1.0)));
        assert!(engine.is_finished(anim));

        let inf = engine.add_number(item, "v", Some(0.0), 1.0, 100.0);
        engine.set_loops(inf, LoopMode::Infinite);
        engine.start(inf);
        let _ = engine.tick(&mut sink, 250.0);
        assert!((sink.get(item, "v").unwrap().as_f64().unwrap() - 0.5).abs() < 1e-9);
        assert!(engine.is_running(inf));
        assert!(!engine.is_finished(inf));

        // Pause/resume.
        engine.pause(inf);
        let _ = engine.tick(&mut sink, 100.0);
        assert!((sink.get(item, "v").unwrap().as_f64().unwrap() - 0.5).abs() < 1e-9);
        engine.resume(inf);
        let _ = engine.tick(&mut sink, 50.0);
        assert!((sink.get(item, "v").unwrap().as_f64().unwrap() - 0.0).abs() < 1e-9);
        engine.stop(inf);
        assert!(!engine.is_running(inf));
        assert!(!engine.is_finished(inf));
    }

    #[test]
    fn behavior_animates_property_changes() {
        let mut sink = MemorySink::new();
        let item = ItemId(4);
        sink.set(item, "opacity", QuickValue::Number(0.0));
        let mut engine = AnimationEngine::new();
        engine.add_behavior(
            item,
            "opacity",
            BehaviorConfig {
                duration_ms: 100.0,
                easing: Easing::Linear,
            },
        );
        assert!(engine.set_property_with_behavior(
            &mut sink,
            item,
            "opacity",
            QuickValue::Number(1.0)
        ));
        assert_eq!(sink.get(item, "opacity"), Some(&QuickValue::Number(0.0)));
        let tick = engine.tick(&mut sink, 50.0);
        assert!(tick.applied.iter().any(|a| a.animation.is_none()));
        assert!((sink.get(item, "opacity").unwrap().as_f64().unwrap() - 0.5).abs() < 1e-9);
        let tick = engine.tick(&mut sink, 50.0);
        assert!(tick.behavior_finished.contains(&(item, "opacity".to_string())));
        assert_eq!(sink.get(item, "opacity"), Some(&QuickValue::Number(1.0)));
        assert_eq!(engine.active_behavior_count(), 0);

        // External change notification with old/new values.
        assert!(engine.notify_property_change(
            item,
            "opacity",
            QuickValue::Number(1.0),
            QuickValue::Number(0.0)
        ));
        let _ = engine.tick(&mut sink, 25.0);
        assert!((sink.get(item, "opacity").unwrap().as_f64().unwrap() - 0.75).abs() < 1e-9);

        // No behavior -> immediate write.
        let other = ItemId(5);
        assert!(!engine.set_property_with_behavior(
            &mut sink,
            other,
            "x",
            QuickValue::Number(42.0)
        ));
        assert_eq!(sink.get(other, "x"), Some(&QuickValue::Number(42.0)));
        assert!(!engine.notify_property_change(
            other,
            "x",
            QuickValue::Number(0.0),
            QuickValue::Number(1.0)
        ));
    }
}
