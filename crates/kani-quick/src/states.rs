// SPDX-License-Identifier: AGPL-3.0-only
//! Lightweight states/transitions model: `State`, `PropertyChanges`,
//! `AnchorChanges` and `Transition`, with immediate or animated application.

use crate::anchors::{AnchorLine, AnchorTarget};
use crate::animation::{AnimationEngine, AnimationId, Easing};
use crate::item::{ItemArena, ItemId};
use crate::value::QuickValue;

/// One property assignment inside a state (`PropertyChanges`).
#[derive(Clone, Debug, PartialEq)]
pub struct PropertyChange {
    pub item: ItemId,
    pub property: String,
    pub value: QuickValue,
}

impl PropertyChange {
    pub fn new(item: ItemId, property: impl Into<String>, value: QuickValue) -> Self {
        Self {
            item,
            property: property.into(),
            value,
        }
    }
}

/// One anchor line assignment inside a state (`AnchorChanges`).
#[derive(Clone, Debug, PartialEq)]
pub struct AnchorChange {
    pub item: ItemId,
    pub line: AnchorLine,
    /// `None` clears the anchor line (QML `undefined`).
    pub target: Option<AnchorTarget>,
}

impl AnchorChange {
    pub fn new(item: ItemId, line: AnchorLine, target: Option<AnchorTarget>) -> Self {
        Self {
            item,
            line,
            target,
        }
    }
}

/// A named state with property and anchor changes.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub name: String,
    pub property_changes: Vec<PropertyChange>,
    pub anchor_changes: Vec<AnchorChange>,
}

impl State {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            property_changes: Vec::new(),
            anchor_changes: Vec::new(),
        }
    }

    pub fn with_property_change(mut self, change: PropertyChange) -> Self {
        self.property_changes.push(change);
        self
    }

    pub fn with_anchor_change(mut self, change: AnchorChange) -> Self {
        self.anchor_changes.push(change);
        self
    }

    pub fn add_property_change(
        &mut self,
        item: ItemId,
        property: impl Into<String>,
        value: QuickValue,
    ) {
        self.property_changes
            .push(PropertyChange::new(item, property, value));
    }

    pub fn add_anchor_change(
        &mut self,
        item: ItemId,
        line: AnchorLine,
        target: Option<AnchorTarget>,
    ) {
        self.anchor_changes
            .push(AnchorChange::new(item, line, target));
    }
}

/// A transition between two states.
///
/// `from`/`to` use `None` or `Some("*")` as wildcard; the base (no state) name
/// is the empty string `""`.
#[derive(Clone, Debug, PartialEq)]
pub struct Transition {
    pub from: Option<String>,
    pub to: Option<String>,
    pub duration_ms: f64,
    pub easing: Easing,
}

impl Default for Transition {
    fn default() -> Self {
        Self {
            from: None,
            to: None,
            duration_ms: 250.0,
            easing: Easing::Linear,
        }
    }
}

impl Transition {
    pub fn new(from: Option<&str>, to: Option<&str>, duration_ms: f64, easing: Easing) -> Self {
        Self {
            from: from.map(|s| s.to_string()),
            to: to.map(|s| s.to_string()),
            duration_ms: duration_ms.max(0.0),
            easing,
        }
    }

    pub fn matches(&self, from: &str, to: &str) -> bool {
        let wildcard = |value: &Option<String>, current: &str| match value {
            None => true,
            Some(v) if v == "*" => true,
            Some(v) => v == current,
        };
        wildcard(&self.from, from) && wildcard(&self.to, to)
    }
}

/// Result of applying a state.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StateApplyReport {
    pub from: String,
    pub to: String,
    pub transition: Option<Transition>,
    /// Property changes that were applied immediately (no animation).
    pub applied: Vec<PropertyChange>,
    /// Property changes driven by animations created on the engine.
    pub animated: Vec<AnimationId>,
    pub anchor_changes: usize,
}

/// A collection of states and transitions with a current-state pointer.
#[derive(Clone, Debug, Default)]
pub struct StateMachine {
    states: Vec<State>,
    transitions: Vec<Transition>,
    current: String,
}

impl StateMachine {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_state(&mut self, state: State) {
        if let Some(existing) = self.states.iter_mut().find(|s| s.name == state.name) {
            *existing = state;
        } else {
            self.states.push(state);
        }
    }

    pub fn add_transition(&mut self, transition: Transition) {
        self.transitions.push(transition);
    }

    pub fn states(&self) -> &[State] {
        &self.states
    }

    pub fn transitions(&self) -> &[Transition] {
        &self.transitions
    }

    pub fn state(&self, name: &str) -> Option<&State> {
        self.states.iter().find(|s| s.name == name)
    }

    /// Current state name; empty string is the base state.
    pub fn current(&self) -> &str {
        &self.current
    }

    pub fn find_transition(&self, from: &str, to: &str) -> Option<&Transition> {
        self.transitions.iter().find(|t| t.matches(from, to))
    }

    fn apply_anchor_changes(arena: &mut ItemArena, state: &State) -> usize {
        let mut count = 0;
        for change in &state.anchor_changes {
            if let Some(item) = arena.item_mut(change.item) {
                match change.target {
                    Some(target) => {
                        item.anchors.set_line(change.line, target);
                        count += 1;
                    }
                    None => {
                        item.anchors.clear_line(change.line);
                        count += 1;
                    }
                }
            }
        }
        count
    }

    /// Apply a state immediately (no animation).
    pub fn set_state(&mut self, name: &str, arena: &mut ItemArena) -> StateApplyReport {
        let from = self.current.clone();
        let state = self
            .state(name)
            .cloned()
            .unwrap_or_else(|| State::new(name));
        let transition = self.find_transition(&from, name).cloned();
        let mut report = StateApplyReport {
            from: from.clone(),
            to: name.to_string(),
            transition,
            ..StateApplyReport::default()
        };
        for change in &state.property_changes {
            arena.set_property(change.item, &change.property, change.value.clone());
            report.applied.push(change.clone());
        }
        report.anchor_changes = Self::apply_anchor_changes(arena, &state);
        self.current = name.to_string();
        report
    }

    /// Apply a state; property changes are animated when a matching transition
    /// with a positive duration exists, while anchor changes apply immediately
    /// (call [`crate::resolve_tree`] afterwards).
    pub fn set_state_animated(
        &mut self,
        name: &str,
        arena: &mut ItemArena,
        engine: &mut AnimationEngine,
    ) -> StateApplyReport {
        let from = self.current.clone();
        let state = self
            .state(name)
            .cloned()
            .unwrap_or_else(|| State::new(name));
        let transition = self.find_transition(&from, name).cloned();
        let mut report = StateApplyReport {
            from: from.clone(),
            to: name.to_string(),
            transition: transition.clone(),
            ..StateApplyReport::default()
        };
        let animated = transition
            .as_ref()
            .is_some_and(|t| t.duration_ms > 0.0);
        for change in &state.property_changes {
            if animated {
                let current = arena
                    .property(change.item, &change.property)
                    .unwrap_or(QuickValue::Null);
                let anim = engine.add_property(
                    change.item,
                    change.property.clone(),
                    Some(current),
                    change.value.clone(),
                    transition.as_ref().map(|t| t.duration_ms).unwrap_or(0.0),
                );
                if let Some(t) = &transition {
                    engine.set_easing(anim, t.easing);
                }
                engine.start(anim);
                report.animated.push(anim);
            } else {
                arena.set_property(change.item, &change.property, change.value.clone());
                report.applied.push(change.clone());
            }
        }
        report.anchor_changes = Self::apply_anchor_changes(arena, &state);
        self.current = name.to_string();
        report
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::anchors::AnchorTarget;
    use crate::anchors::Margins;

    #[test]
    fn state_applies_property_and_anchor_changes() {
        let mut arena = ItemArena::new();
        let root = arena.create(None, "Rectangle");
        arena.set_size(root, 400.0, 200.0);
        let child = arena.create(Some(root), "Rectangle");
        arena.set_size(child, 100.0, 40.0);
        arena.set_x(child, 10.0);
        arena.set_y(child, 20.0);

        let mut machine = StateMachine::new();
        let mut moved = State::new("moved");
        moved.add_property_change(child, "opacity", QuickValue::Number(0.5));
        moved.add_anchor_change(
            child,
            AnchorLine::Right,
            Some(AnchorTarget::Parent),
        );
        machine.add_state(moved);

        machine.add_transition(Transition::new(
            Some(""),
            Some("moved"),
            200.0,
            Easing::InQuad,
        ));

        let report = machine.set_state("moved", &mut arena);
        assert_eq!(report.from, "");
        assert_eq!(report.to, "moved");
        assert_eq!(report.applied.len(), 1);
        assert_eq!(report.anchor_changes, 1);
        assert!(report.transition.is_some());
        assert!((arena.property(child, "opacity").unwrap().as_f64().unwrap() - 0.5).abs() < 1e-9);
        crate::resolve_anchors(&mut arena);
        let item = arena.get(child).unwrap();
        // right anchored to parent.right -> x = 400 - 100 = 300
        assert!((item.x() - 300.0).abs() < 1e-3);
    }

    #[test]
    fn animated_transition_drives_property_animations() {
        let mut arena = ItemArena::new();
        let root = arena.create(None, "Rectangle");
        arena.set_size(root, 300.0, 200.0);
        let child = arena.create(Some(root), "Rectangle");
        arena.set_size(child, 100.0, 40.0);
        arena.set_property(child, "opacity", QuickValue::Number(0.0));

        let mut machine = StateMachine::new();
        let mut shown = State::new("shown");
        shown.add_property_change(child, "opacity", QuickValue::Number(1.0));
        shown.add_anchor_change(child, AnchorLine::Top, Some(AnchorTarget::Parent));
        machine.add_state(shown);
        machine.add_transition(Transition::new(
            None,
            Some("shown"),
            100.0,
            Easing::Linear,
        ));

        let mut engine = AnimationEngine::new();
        let report = machine.set_state_animated("shown", &mut arena, &mut engine);
        assert_eq!(report.animated.len(), 1);
        assert!(report.applied.is_empty());
        assert_eq!(report.anchor_changes, 1);
        // Immediate property value is still the old one until the tick.
        assert_eq!(arena.property(child, "opacity"), Some(QuickValue::Number(0.0)));
        let _ = engine.tick(&mut arena, 50.0);
        assert_eq!(arena.property(child, "opacity"), Some(QuickValue::Number(0.5)));
        let _ = engine.tick(&mut arena, 50.0);
        assert_eq!(arena.property(child, "opacity"), Some(QuickValue::Number(1.0)));
        assert!(engine.is_finished(report.animated[0]));

        // No transition -> immediate.
        let mut immediate = State::new("off");
        immediate.add_property_change(child, "opacity", QuickValue::Number(0.25));
        machine.add_state(immediate);
        let report = machine.set_state_animated("off", &mut arena, &mut engine);
        assert!(report.animated.is_empty());
        assert_eq!(report.applied.len(), 1);
        assert_eq!(arena.property(child, "opacity"), Some(QuickValue::Number(0.25)));
    }

    #[test]
    fn transition_wildcards_and_anchor_clearing() {
        let transition = Transition::new(Some("*"), Some("open"), 100.0, Easing::Linear);
        assert!(transition.matches("", "open"));
        assert!(transition.matches("closed", "open"));
        assert!(!transition.matches("closed", "closed"));
        let mut arena = ItemArena::new();
        let root = arena.create(None, "Rectangle");
        arena.set_size(root, 100.0, 100.0);
        let child = arena.create(Some(root), "Rectangle");
        arena.set_size(child, 30.0, 30.0);
        arena.item_mut(child).unwrap().anchors.set_fill(AnchorTarget::Parent);
        arena.item_mut(child).unwrap().anchors.margins = Margins::all(5.0);
        crate::resolve_anchors(&mut arena);
        assert!((arena.get(child).unwrap().width() - 90.0).abs() < 1e-3);

        let mut machine = StateMachine::new();
        let mut base = State::new("base");
        base.add_anchor_change(child, AnchorLine::Left, None);
        machine.add_state(base);
        let _ = machine.set_state("base", &mut arena);
        // Clearing left keeps fill for other edges? effective fill supplies
        // left anyway unless fill itself is cleared, so verify via direct
        // clearing of fill isn't expressible via AnchorLine; instead verify
        // line clear works on an explicit line.
        arena.item_mut(child).unwrap().anchors.clear_all();
        arena.item_mut(child).unwrap().anchors.set_left(AnchorTarget::Parent);
        let mut cleared = State::new("cleared");
        cleared.add_anchor_change(child, AnchorLine::Left, None);
        machine.add_state(cleared);
        let _ = machine.set_state("cleared", &mut arena);
        assert!(arena.get(child).unwrap().anchors.left.is_none());
    }
}
