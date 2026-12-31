// SPDX-License-Identifier: AGPL-3.0-only
//! Pure-Rust QtQuick core for the Kani engine.
//!
//! `kani-quick` has no Qt, cxx, QML runtime, renderer or Wayland dependency.
//! It provides the scene-facing QML semantics that the QML runtime drives and
//! the renderer consumes:
//!
//! * [`item`]: stable-arena item tree (`ItemArena`, `ItemId`, `Item`) with
//!   parent/children/default `data`, dynamic properties, geometry/visual flags,
//!   transforms and dirty scheduling.
//! * [`anchors`]: QtQuick anchors with margins/offsets, bounded resolution and
//!   conflict/cycle diagnostics.
//! * [`layout`]: `Row`, `Column`, `Grid`, `Flow` positioners and
//!   `RowLayout`, `ColumnLayout`, `GridLayout` with `Layout.*` attached
//!   properties.
//! * [`text`]: [`text::TextMeasurer`] hook plus deterministic approximate text
//!   metrics, wrapping, elision and alignment boxes.
//! * [`input`]: transformed hit-testing, pointer/tap/drag/point/wheel handlers,
//!   hover, focus chain, key events and shortcuts.
//! * [`animation`]: Qt easing curves, number/color/property animations,
//!   sequential/parallel/pause groups, loops and `Behavior on`.
//!
//! ```no_run
//! use kani_quick::{AnchorTarget, ItemArena, resolve_tree};
//!
//! let mut arena = ItemArena::new();
//! let root = arena.create(None, "Rectangle");
//! arena.set_size(root, 800.0, 40.0);
//! let bar = arena.create(Some(root), "Rectangle");
//! arena.item_mut(bar).unwrap().anchors.set_left(AnchorTarget::Parent);
//! arena.item_mut(bar).unwrap().anchors.set_right(AnchorTarget::Parent);
//! arena.item_mut(bar).unwrap().anchors.margins = kani_quick::Margins::new(10.0, 4.0, 10.0, 4.0);
//! arena.item_mut(bar).unwrap().anchors.set_top(AnchorTarget::Parent);
//! arena.item_mut(bar).unwrap().anchors.set_bottom(AnchorTarget::Parent);
//! let report = resolve_tree(&mut arena);
//! assert!(report.anchor_diagnostics.is_empty());
//! ```

pub mod anchors;
pub mod animation;
pub mod geometry;
pub mod input;
pub mod item;
pub mod layout;
pub mod states;
pub mod text;
pub mod value;
pub mod views;

pub use anchors::{
    AnchorLine, AnchorProblem, AnchorReport, AnchorTarget, Anchors, Margins, resolve_anchors,
};
pub use animation::{
    AnimationEngine, AnimationId, AnimationTick, AppliedValue, BehaviorConfig, Easing, LoopMode,
    MemorySink, PropertySink,
};
pub use geometry::{Affine2D, Point, Rect, Size};
pub use input::{
    DragAxisLock, DragConfig, HandlerId, HandlerKind, InputEvent, InputKind,
    InputMask, InputSystem, Key, KeyChord, KeyEvent, Modifiers, MouseAreaConfig, PointConfig,
    PointerButton, PointerButtons, ShortcutId, ShortcutRegistry, TapConfig,
};
pub use item::{
    DirtyFlags, Item, ItemArena, ItemError, ItemId, Transform, TransformOrigin,
};
pub use layout::{
    Alignment, FlowDirection, HAlign, LayoutAttached, LayoutParams, LayoutReport, Padding, VAlign,
    resolve_layouts,
};
pub use states::{
    AnchorChange, PropertyChange, State, StateApplyReport, StateMachine, Transition,
};
pub use views::{
    FlickableState, ListViewLayout, Orientation, ScrollPosition,
};
pub use text::{
    ApproximateTextMeasurer, CallbackMeasurer, FontMetrics, FontStyle, TextAlign, TextElide,
    TextLayout, TextLayoutInput, TextLine, TextMeasurer, TextMetrics, TextStyle, TextVAlign,
    TextWrap, layout_text, measure_text,
};
pub use value::{Color, ColorParseError, QuickValue};

/// Summary returned by [`resolve_tree`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TreeUpdateReport {
    pub iterations: u32,
    pub layout_passes: u32,
    pub anchor_passes: u32,
    pub layout_changed: bool,
    pub anchor_changed: bool,
    pub anchor_diagnostics: Vec<AnchorProblem>,
}

impl TreeUpdateReport {
    pub fn has_anchor_problems(&self) -> bool {
        !self.anchor_diagnostics.is_empty()
    }
}

/// Resolve layouts (bottom-up) and anchors (iteratively) until convergence,
/// bounded by a small combined iteration limit, then clear dirty flags.
pub fn resolve_tree(arena: &mut ItemArena) -> TreeUpdateReport {
    let mut report = TreeUpdateReport::default();
    for iter in 0..4 {
        report.iterations = iter + 1;
        let layout_report = layout::resolve_layouts(arena);
        let anchor_report = anchors::resolve_anchors(arena);
        report.layout_passes += layout_report.passes;
        report.anchor_passes += anchor_report.passes;
        report.layout_changed |= layout_report.changed;
        report.anchor_changed |= anchor_report.changed;
        if iter == 0 {
            report.anchor_diagnostics = anchor_report.diagnostics.clone();
        }
        if !layout_report.changed && !anchor_report.changed {
            break;
        }
    }
    arena.clear_dirty();
    report
}
