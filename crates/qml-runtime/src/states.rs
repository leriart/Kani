//! Headless QtQuick states/transitions implementation for the QML engine.
//!
//! The public types mirror the declarative `State`, `PropertyChanges` and
//! `Transition` elements. The runtime keeps per-owner base values so leaving
//! a state restores the previous property values, and drives matching
//! transition animations through [`Engine::tick`].

use std::collections::HashSet;

use crate::engine::{Engine, EasingSpec};
use crate::object::ObjectId;
use crate::value::QmlValue;

/// One property change recorded in an active state.
#[derive(Clone, Debug)]
pub(crate) struct AppliedChange {
    pub target: ObjectId,
    pub property: String,
    pub base_value: QmlValue,
    pub restore_entry: bool,
}

/// State currently active on one owner object.
#[derive(Clone, Debug, Default)]
pub(crate) struct OwnerState {
    pub current: String,
    pub applied: Vec<AppliedChange>,
}

/// Resolved `PropertyChanges` entry for a state.
#[derive(Clone, Debug)]
pub(crate) struct StateChangeSpec {
    pub target: ObjectId,
    pub property: String,
    pub value: QmlValue,
    pub restore_entry: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct StateTransitionRun {
    pub target: ObjectId,
    pub property: String,
    pub from_value: QmlValue,
    pub to_value: QmlValue,
    pub duration: f64,
    pub elapsed: f64,
    pub easing: EasingSpec,
}

#[derive(Clone, Debug)]
pub(crate) struct ActiveStateTransition {
    pub owner: ObjectId,
    pub transition: Option<ObjectId>,
    pub runs: Vec<StateTransitionRun>,
    pub final_values: Vec<(ObjectId, String, QmlValue)>,
}

const RESERVED_PROPERTY_CHANGE_PROPS: &[&str] = &[
    "target",
    "name",
    "value",
    "restoreEntry",
    "restoreEntryValues",
    "explicit",
    "objectName",
];

fn easing_from_group(engine: &Engine, animation: ObjectId) -> EasingSpec {
    let mut spec = EasingSpec::default();
    let Some(group) = engine
        .group_objects
        .get(&(animation, "easing".to_string()))
        .copied()
    else {
        return spec;
    };
    if let Ok(value) = engine.get_property(group, "type") {
        match value {
            QmlValue::Number(number) => spec.curve = number as i32,
            QmlValue::String(name) => spec.curve = easing_curve_from_name(&name),
            _ => {}
        }
    }
    if let Ok(value) = engine.get_property(group, "amplitude") {
        if let Some(number) = value.as_f64() {
            spec.amplitude = number;
        }
    }
    if let Ok(value) = engine.get_property(group, "period") {
        if let Some(number) = value.as_f64() {
            spec.period = number;
        }
    }
    if let Ok(value) = engine.get_property(group, "overshoot") {
        if let Some(number) = value.as_f64() {
            spec.overshoot = number;
        }
    }
    spec
}

fn easing_curve_from_name(name: &str) -> i32 {
    match name {
        "Linear" => 0,
        "InQuad" => 1,
        "OutQuad" => 2,
        "InOutQuad" => 3,
        "InCubic" => 4,
        "OutCubic" => 5,
        "InOutCubic" => 6,
        "InQuart" => 7,
        "OutQuart" => 8,
        "InOutQuart" => 9,
        "InQuint" => 10,
        "OutQuint" => 11,
        "InOutQuint" => 12,
        "InSine" => 13,
        "OutSine" => 14,
        "InOutSine" => 15,
        "InExpo" => 16,
        "OutExpo" => 17,
        "InOutExpo" => 18,
        "InElastic" => 19,
        "OutElastic" => 20,
        "InOutElastic" => 21,
        "InBack" => 22,
        "OutBack" => 23,
        "InOutBack" => 24,
        _ => 0,
    }
}

impl Engine {
    fn state_objects(&self, owner: ObjectId) -> Vec<ObjectId> {
        let mut out = Vec::new();
        if let Ok(value) = self.get_property(owner, "states") {
            if let QmlValue::Array(items) = value {
                for item in items {
                    if let QmlValue::Object(id) = item {
                        if self
                            .objects
                            .get(&id)
                            .is_some_and(|obj| obj.type_name == "State" && !obj.destroyed)
                            && !out.contains(&id)
                        {
                            out.push(id);
                        }
                    }
                }
            }
        }
        if let Some(obj) = self.objects.get(&owner) {
            for child in &obj.children {
                if self.objects.get(child).is_some_and(|child_obj| {
                    child_obj.type_name == "State" && !child_obj.destroyed
                }) && !out.contains(child)
                {
                    out.push(*child);
                }
            }
        }
        out
    }

    fn transition_objects(&self, owner: ObjectId) -> Vec<ObjectId> {
        let mut out = Vec::new();
        if let Ok(value) = self.get_property(owner, "transitions") {
            if let QmlValue::Array(items) = value {
                for item in items {
                    if let QmlValue::Object(id) = item {
                        if self
                            .objects
                            .get(&id)
                            .is_some_and(|obj| obj.type_name == "Transition" && !obj.destroyed)
                            && !out.contains(&id)
                        {
                            out.push(id);
                        }
                    }
                }
            }
        }
        if let Some(obj) = self.objects.get(&owner) {
            for child in &obj.children {
                if self.objects.get(child).is_some_and(|child_obj| {
                    child_obj.type_name == "Transition" && !child_obj.destroyed
                }) && !out.contains(child)
                {
                    out.push(*child);
                }
            }
        }
        out
    }

    fn transition_child_animations(&self, transition: ObjectId) -> Vec<ObjectId> {
        let mut out = Vec::new();
        if let Ok(value) = self.get_property(transition, "animations") {
            if let QmlValue::Array(items) = value {
                for item in items {
                    if let QmlValue::Object(id) = item {
                        if self.objects.get(&id).is_some_and(|obj| !obj.destroyed)
                            && !out.contains(&id)
                        {
                            out.push(id);
                        }
                    }
                }
            }
        }
        if let Some(obj) = self.objects.get(&transition) {
            for child in &obj.children {
                if let Some(child_obj) = self.objects.get(child) {
                    if child_obj.destroyed {
                        continue;
                    }
                    if matches!(
                        child_obj.type_name.as_str(),
                        "NumberAnimation"
                            | "ColorAnimation"
                            | "PropertyAnimation"
                            | "RotationAnimation"
                            | "OpacityAnimator"
                            | "RotationAnimator"
                            | "ScaleAnimator"
                    ) && !out.contains(child)
                    {
                        out.push(*child);
                    }
                }
            }
        }
        out
    }

    fn state_name_of(&self, state: ObjectId) -> String {
        self.get_property(state, "name")
            .map(|value| value.to_js_string())
            .unwrap_or_default()
    }

    fn collect_state_changes(&self, owner: ObjectId, state: ObjectId) -> Vec<StateChangeSpec> {
        let mut out = Vec::new();
        let state_children = self
            .objects
            .get(&state)
            .map(|obj| obj.children.clone())
            .unwrap_or_default();
        for child in state_children {
            let Some(change_obj) = self.objects.get(&child) else {
                continue;
            };
            if change_obj.type_name != "PropertyChanges" || change_obj.destroyed {
                continue;
            }
            let restore_entry = self
                .get_property(child, "restoreEntry")
                .map(|v| v.is_truthy())
                .unwrap_or(true)
                && self
                    .get_property(child, "restoreEntryValues")
                    .map(|v| v.is_truthy())
                    .unwrap_or(true);
            let target = self
                .get_property(child, "target")
                .ok()
                .and_then(|value| value.as_object())
                .filter(|id| self.objects.contains_key(id))
                .unwrap_or(owner);
            let explicit_name = self
                .get_property(child, "name")
                .map(|value| value.to_js_string())
                .unwrap_or_default();
            if !explicit_name.is_empty() {
                let value = self
                    .get_property(child, "value")
                    .unwrap_or(QmlValue::Undefined);
                out.push(StateChangeSpec {
                    target,
                    property: explicit_name,
                    value,
                    restore_entry,
                });
            } else {
                let names: Vec<String> = change_obj
                    .properties
                    .iter()
                    .map(|p| p.name.clone())
                    .filter(|name| !RESERVED_PROPERTY_CHANGE_PROPS.contains(&name.as_str()))
                    .collect();
                for name in names {
                    let value = self
                        .get_property(child, &name)
                        .unwrap_or(QmlValue::Undefined);
                    out.push(StateChangeSpec {
                        target,
                        property: name,
                        value,
                        restore_entry,
                    });
                }
                let dynamic_names: Vec<String> = change_obj
                    .dynamic_properties
                    .keys()
                    .filter(|name| !RESERVED_PROPERTY_CHANGE_PROPS.contains(&name.as_str()))
                    .cloned()
                    .collect();
                for name in dynamic_names {
                    let value = self
                        .get_property(child, &name)
                        .unwrap_or(QmlValue::Undefined);
                    if !out.iter().any(|spec| spec.target == target && spec.property == name) {
                        out.push(StateChangeSpec {
                            target,
                            property: name,
                            value,
                            restore_entry,
                        });
                    }
                }
            }
        }
        out
    }

    fn transition_matches(&self, transition: ObjectId, from: &str, to: &str) -> bool {
        let from_spec = self
            .get_property(transition, "from")
            .map(|value| value.to_js_string())
            .unwrap_or_else(|_| "*".to_string());
        let to_spec = self
            .get_property(transition, "to")
            .map(|value| value.to_js_string())
            .unwrap_or_else(|_| "*".to_string());
        let matches = |spec: &str, current: &str| spec == "*" || spec == current;
        matches(&from_spec, from) && matches(&to_spec, to)
    }

    fn animation_properties(&self, animation: ObjectId) -> Vec<String> {
        let mut props = Vec::new();
        for key in ["property", "properties"] {
            if let Ok(value) = self.get_property(animation, key) {
                let text = value.to_js_string();
                for part in text.split([',', ' ', '\t', '\n']) {
                    let part = part.trim();
                    if !part.is_empty() && !props.iter().any(|p: &String| p == part) {
                        props.push(part.to_string());
                    }
                }
            }
        }
        if props.is_empty() {
            let type_name = self
                .objects
                .get(&animation)
                .map(|obj| obj.type_name.as_str())
                .unwrap_or("");
            match type_name {
                "RotationAnimation" | "RotationAnimator" => props.push("rotation".to_string()),
                "OpacityAnimator" => props.push("opacity".to_string()),
                "ScaleAnimator" => props.push("scale".to_string()),
                _ => {}
            }
        }
        props
    }

    fn animation_target(&self, animation: ObjectId) -> Option<ObjectId> {
        self.get_property(animation, "target")
            .ok()
            .and_then(|value| value.as_object())
            .filter(|id| self.objects.contains_key(id))
    }

    fn animation_duration_ms(&self, animation: ObjectId) -> f64 {
        self.get_property(animation, "duration")
            .ok()
            .and_then(|value| value.as_f64())
            .filter(|value| value.is_finite() && *value >= 0.0)
            .unwrap_or(250.0)
    }

    fn set_transition_running(&mut self, transition: ObjectId, running: bool) {
        let Some(pid) = self.property_id(transition, "running") else {
            return;
        };
        let previous = self.behavior_bypass;
        self.behavior_bypass = true;
        let _ = self.assign_property_id(pid, QmlValue::Bool(running), false, false);
        self.behavior_bypass = previous;
    }

    fn cancel_owner_transitions(&mut self, owner: ObjectId) {
        let mut kept = Vec::new();
        let mut cancelled = Vec::new();
        for transition in std::mem::take(&mut self.active_state_transitions) {
            if transition.owner == owner {
                if let Some(transition_object) = transition.transition {
                    if !cancelled.contains(&transition_object) {
                        cancelled.push(transition_object);
                    }
                }
            } else {
                kept.push(transition);
            }
        }
        self.active_state_transitions = kept;
        for transition in cancelled {
            self.set_transition_running(transition, false);
        }
    }

    fn apply_state_value(
        &mut self,
        target: ObjectId,
        property: &str,
        value: QmlValue,
        bypass_behavior: bool,
        break_binding: bool,
    ) {
        if !self.objects.contains_key(&target) {
            return;
        }
        let previous = self.behavior_bypass;
        if bypass_behavior {
            self.behavior_bypass = true;
        }
        let _ = self.assign_named_property(
            target,
            property,
            value,
            break_binding,
            false,
        );
        self.behavior_bypass = previous;
    }

    /// Apply a transition between two state names for `owner`. This is called
    /// when the owner's `state` property changes or a state `when` condition
    /// activates.
    pub(crate) fn perform_state_change(&mut self, owner: ObjectId, new_state: &str) {
        self.perform_state_change_with(owner, new_state, true);
    }

    fn perform_state_change_with(
        &mut self,
        owner: ObjectId,
        new_state: &str,
        allow_transition: bool,
    ) {
        if !self.objects.contains_key(&owner) {
            return;
        }
        let old_state_name = self
            .owner_states
            .get(&owner)
            .map(|state| state.current.clone())
            .unwrap_or_default();
        if old_state_name == new_state {
            // Make sure an entry exists even for the base state.
            self.owner_states
                .entry(owner)
                .or_insert_with(|| OwnerState {
                    current: new_state.to_string(),
                    applied: Vec::new(),
                });
            return;
        }
        let old_applied = self
            .owner_states
            .get(&owner)
            .map(|state| state.applied.clone())
            .unwrap_or_default();
        let mut new_specs = Vec::new();
        if !new_state.is_empty() {
            let states = self.state_objects(owner);
            if let Some(state_obj) = states
                .into_iter()
                .find(|state| self.state_name_of(*state) == new_state)
            {
                new_specs = self.collect_state_changes(owner, state_obj);
            }
        }

        self.cancel_owner_transitions(owner);

        // Build new applied records, preserving the base value established by
        // the previous state when both states touch the same property.
        let mut new_applied = Vec::new();
        for spec in &new_specs {
            let base_value = old_applied
                .iter()
                .find(|change| change.target == spec.target && change.property == spec.property)
                .map(|change| change.base_value.clone())
                .unwrap_or_else(|| {
                    self.get_property(spec.target, &spec.property)
                        .unwrap_or(QmlValue::Undefined)
                });
            new_applied.push(AppliedChange {
                target: spec.target,
                property: spec.property.clone(),
                base_value,
                restore_entry: spec.restore_entry,
            });
        }

        // Pending writes: restore properties leaving the old state unless the
        // new state overrides them, then apply the new state's changes.
        struct PendingWrite {
            target: ObjectId,
            property: String,
            from_value: QmlValue,
            to_value: QmlValue,
        }
        let mut pending: Vec<PendingWrite> = Vec::new();
        for old in &old_applied {
            if !old.restore_entry {
                continue;
            }
            let overridden = new_specs
                .iter()
                .any(|spec| spec.target == old.target && spec.property == old.property);
            if overridden {
                continue;
            }
            let current = self
                .get_property(old.target, &old.property)
                .unwrap_or(QmlValue::Undefined);
            pending.push(PendingWrite {
                target: old.target,
                property: old.property.clone(),
                from_value: current,
                to_value: old.base_value.clone(),
            });
        }
        for spec in &new_specs {
            let current = self
                .get_property(spec.target, &spec.property)
                .unwrap_or(QmlValue::Undefined);
            pending.push(PendingWrite {
                target: spec.target,
                property: spec.property.clone(),
                from_value: current,
                to_value: spec.value.clone(),
            });
        }

        let transition = if allow_transition {
            self.transition_objects(owner)
                .into_iter()
                .find(|transition| {
                    self.get_property(*transition, "enabled")
                        .map(|v| v.is_truthy())
                        .unwrap_or(true)
                        && self.transition_matches(*transition, &old_state_name, new_state)
                })
        } else {
            None
        };
        let animation_ids = transition
            .map(|transition| self.transition_child_animations(transition))
            .unwrap_or_default();

        let mut runs = Vec::new();
        let mut final_values = Vec::new();
        for write in pending {
            if !self.objects.contains_key(&write.target) {
                continue;
            }
            let mut matched = None;
            for animation in &animation_ids {
                let props = self.animation_properties(*animation);
                let target_ok = self
                    .animation_target(*animation)
                    .map(|target| target == write.target)
                    .unwrap_or(true);
                let prop_ok = props.is_empty()
                    || props.iter().any(|prop| prop == &write.property);
                if target_ok && prop_ok {
                    matched = Some(*animation);
                    break;
                }
            }
            if let Some(animation) = matched {
                let from_value = match self.get_property(animation, "from") {
                    Ok(QmlValue::Undefined) | Ok(QmlValue::Null) | Err(_) => {
                        write.from_value.clone()
                    }
                    Ok(value) => value,
                };
                let to_value = match self.get_property(animation, "to") {
                    Ok(QmlValue::Undefined) | Ok(QmlValue::Null) | Err(_) => {
                        write.to_value.clone()
                    }
                    Ok(value) => value,
                };
                let duration = self.animation_duration_ms(animation);
                final_values.push((
                    write.target,
                    write.property.clone(),
                    to_value.clone(),
                ));
                if duration <= 0.0 {
                    self.apply_state_value(
                        write.target,
                        &write.property,
                        to_value,
                        true,
                        true,
                    );
                } else {
                    runs.push(StateTransitionRun {
                        target: write.target,
                        property: write.property.clone(),
                        from_value,
                        to_value,
                        duration,
                        elapsed: 0.0,
                        easing: easing_from_group(self, animation),
                    });
                }
            } else {
                // No transition animation matched: apply immediately and let
                // any `Behavior on` animation drive the change.
                self.apply_state_value(
                    write.target,
                    &write.property,
                    write.to_value.clone(),
                    false,
                    true,
                );
            }
        }

        self.owner_states.insert(
            owner,
            OwnerState {
                current: new_state.to_string(),
                applied: new_applied,
            },
        );

        if let Some(transition_object) = transition {
            if runs.is_empty() {
                self.pending_signals.push_back(crate::engine::PendingSignal {
                    object: transition_object,
                    signal: "finished".to_string(),
                    args: Vec::new(),
                });
            } else {
                self.set_transition_running(transition_object, true);
                self.active_state_transitions.push(ActiveStateTransition {
                    owner,
                    transition: Some(transition_object),
                    runs,
                    final_values,
                });
            }
        }
    }

    pub(crate) fn on_state_property_changed(&mut self, owner: ObjectId, new_state: &str) {
        let current = self
            .owner_states
            .get(&owner)
            .map(|state| state.current.clone());
        match current {
            Some(current) if current == new_state => {}
            None if new_state.is_empty() => {
                self.owner_states.insert(owner, OwnerState::default());
            }
            _ => self.perform_state_change(owner, new_state),
        }
    }

    /// Synchronize initial declarative states and automatic `State.when`
    /// conditions. Runs inside `flush()` until no further state changes occur.
    pub(crate) fn sync_states(&mut self) {
        let reapply: Vec<ObjectId> = self.state_reapply_needed.drain().collect();
        for owner in reapply {
            if !self.objects.contains_key(&owner) {
                continue;
            }
            let current = self
                .owner_states
                .get(&owner)
                .map(|state| state.current.clone())
                .unwrap_or_default();
            if current.is_empty() {
                continue;
            }
            let Some(state_obj) = self
                .state_objects(owner)
                .into_iter()
                .find(|state| self.state_name_of(*state) == current)
            else {
                continue;
            };
            let specs = self.collect_state_changes(owner, state_obj);
            for spec in specs {
                if self.objects.contains_key(&spec.target) {
                    self.apply_state_value(
                        spec.target,
                        &spec.property,
                        spec.value,
                        true,
                        true,
                    );
                }
            }
        }
        let owners: Vec<ObjectId> = self
            .objects
            .values()
            .filter(|obj| {
                !obj.destroyed
                    && obj.type_name != "State"
                    && obj.type_name != "PropertyChanges"
                    && obj.type_name != "Transition"
                    && (obj.property_index("state").is_some()
                        || obj.property_index("states").is_some()
                        || obj
                            .children
                            .iter()
                            .any(|child| {
                                self.objects.get(child).is_some_and(|child_obj| {
                                    child_obj.type_name == "State"
                                        || child_obj.type_name == "Transition"
                                })
                            }))
            })
            .map(|obj| obj.id)
            .collect();
        for owner in owners {
            if !self.objects.contains_key(&owner) {
                continue;
            }
            let states = self.state_objects(owner);
            let mut when_desired: Option<String> = None;
            let mut when_names: HashSet<String> = HashSet::new();
            for state in &states {
                let has_when = self
                    .property_id(*state, "when")
                    .is_some_and(|pid| self.target_bindings.contains_key(&pid))
                    || self.objects.get(state).is_some_and(|obj| {
                        obj.property_index("when")
                            .and_then(|index| obj.properties.get(index as usize))
                            .is_some_and(|property| property.line.is_some())
                    });
                if !has_when {
                    continue;
                }
                let name = self.state_name_of(*state);
                when_names.insert(name.clone());
                if self
                    .get_property(*state, "when")
                    .map(|value| value.is_truthy())
                    .unwrap_or(false)
                    && !name.is_empty()
                {
                    when_desired = Some(name);
                }
            }
            let current_prop = self
                .get_property(owner, "state")
                .map(|value| value.to_js_string())
                .unwrap_or_default();
            if let Some(desired) = when_desired {
                if current_prop != desired {
                    let _ = self.assign_named_property(
                        owner,
                        "state",
                        QmlValue::String(desired.clone()),
                        false,
                        false,
                    );
                } else if self
                    .owner_states
                    .get(&owner)
                    .map(|state| state.current.as_str())
                    .unwrap_or("")
                    != desired
                {
                    self.perform_state_change(owner, &desired);
                }
            } else if !current_prop.is_empty() && when_names.contains(&current_prop) {
                let _ = self.assign_named_property(
                    owner,
                    "state",
                    QmlValue::String(String::new()),
                    false,
                    false,
                );
            } else {
                let recorded = self
                    .owner_states
                    .get(&owner)
                    .map(|state| state.current.clone());
                match recorded {
                    None => {
                        if !current_prop.is_empty() {
                            self.perform_state_change_with(owner, &current_prop, false);
                        } else {
                            self.owner_states
                                .insert(owner, OwnerState::default());
                        }
                    }
                    Some(current) if current != current_prop => {
                        self.perform_state_change(owner, &current_prop);
                    }
                    _ => {}
                }
            }
        }
    }

    /// Advance all active state transitions by `dt` milliseconds.
    pub(crate) fn advance_state_transitions(&mut self, dt: f64) {
        if self.active_state_transitions.is_empty() {
            return;
        }
        let dt = dt.max(0.0);
        let active = std::mem::take(&mut self.active_state_transitions);
        let mut remaining = Vec::new();
        for mut transition in active {
            if !self.objects.contains_key(&transition.owner) {
                if let Some(obj) = transition.transition {
                    self.set_transition_running(obj, false);
                }
                continue;
            }
            let mut updates: Vec<(ObjectId, String, QmlValue)> = Vec::new();
            let mut all_done = true;
            for run in &mut transition.runs {
                if run.elapsed >= run.duration {
                    updates.push((run.target, run.property.clone(), run.to_value.clone()));
                    continue;
                }
                run.elapsed += dt;
                let done = run.elapsed >= run.duration;
                let progress = if done {
                    1.0
                } else {
                    (run.elapsed / run.duration).clamp(0.0, 1.0)
                };
                let value = if done {
                    run.to_value.clone()
                } else {
                    let eased = run.easing.ease(progress);
                    crate::engine::interpolate_values(&run.from_value, &run.to_value, eased)
                };
                updates.push((run.target, run.property.clone(), value));
                if !done {
                    all_done = false;
                }
            }
            for (target, property, value) in updates {
                self.apply_state_value(target, &property, value, true, true);
            }
            if all_done {
                for (target, property, value) in std::mem::take(&mut transition.final_values) {
                    self.apply_state_value(target, &property, value, true, true);
                }
                if let Some(transition_object) = transition.transition {
                    self.set_transition_running(transition_object, false);
                    self.pending_signals
                        .push_back(crate::engine::PendingSignal {
                            object: transition_object,
                            signal: "finished".to_string(),
                            args: Vec::new(),
                        });
                }
            } else {
                remaining.push(transition);
            }
        }
        self.active_state_transitions = remaining;
    }
}
