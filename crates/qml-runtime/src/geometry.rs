// SPDX-License-Identifier: AGPL-3.0-only
//! Geometry passes for the headless QML runtime: text implicit sizes,
//! positioner/layout placement and full QtQuick anchor lines.

use kani_quick::{
    measure_text, ApproximateTextMeasurer, FontStyle, TextAlign, TextElide, TextStyle,
    TextVAlign, TextWrap,
};
use crate::engine::Engine;
use crate::object::{BuiltinKind, ObjectId};
use crate::value::QmlValue;

const ANCHOR_PREFIX: &str = "\u{1}anchor:";
const EPSILON: f64 = 0.001;

impl Engine {
    pub(crate) fn resolve_geometry(&mut self) -> bool {
        if self.geometry_active {
            return false;
        }
        self.geometry_active = true;
        let mut changed = false;
        for _ in 0..6 {
            let mut pass = false;
            pass |= self.update_text_metrics();
            pass |= self.update_window_sizes();
            pass |= self.update_layout_geometry();
            pass |= self.update_view_geometry();
            pass |= self.resolve_anchors_geometry();
            changed |= pass;
            if !pass {
                break;
            }
        }
        self.geometry_active = false;
        changed
    }

    fn property_value_ref(&self, object: ObjectId, name: &str) -> Option<&QmlValue> {
        let obj = self.objects.get(&object)?;
        obj.property(name)
            .map(|property| &property.value)
            .or_else(|| obj.dynamic_properties.get(name))
    }

    fn number_property(&self, object: ObjectId, name: &str) -> Option<f64> {
        match self.property_value_ref(object, name) {
            Some(QmlValue::Number(value)) => Some(*value),
            Some(QmlValue::Bool(value)) => Some(if *value { 1.0 } else { 0.0 }),
            _ => None,
        }
    }

    fn bool_property(&self, object: ObjectId, name: &str, fallback: bool) -> bool {
        match self.property_value_ref(object, name) {
            Some(QmlValue::Bool(value)) => *value,
            Some(QmlValue::Number(value)) => *value != 0.0,
            Some(QmlValue::String(value)) => !value.is_empty() && value != "false",
            _ => fallback,
        }
    }

    fn string_property(&self, object: ObjectId, name: &str) -> Option<String> {
        match self.property_value_ref(object, name) {
            Some(QmlValue::String(value)) => Some(value.clone()),
            Some(QmlValue::Number(value)) => Some(value.to_string()),
            Some(QmlValue::Bool(value)) => Some(value.to_string()),
            _ => None,
        }
    }

    fn group_id(&self, owner: ObjectId, prefix: &str) -> Option<ObjectId> {
        if let Some(id) = self.group_objects.get(&(owner, prefix.to_string())) {
            return Some(*id);
        }
        match self.property_value_ref(owner, prefix) {
            Some(QmlValue::Object(id)) => Some(*id),
            _ => None,
        }
    }

    fn group_prefix_number(&self, owner: ObjectId, prefix: &str, name: &str) -> Option<f64> {
        let group = self.group_id(owner, prefix)?;
        self.number_property(group, name)
    }

    fn group_prefix_bool(&self, owner: ObjectId, prefix: &str, name: &str) -> Option<bool> {
        let group = self.group_id(owner, prefix)?;
        self.property_value_ref(group, name).map(QmlValue::is_truthy)
    }

    fn has_binding(&self, object: ObjectId, name: &str) -> bool {
        self.property_id(object, name)
            .is_some_and(|pid| self.target_bindings.contains_key(&pid))
    }

    fn anchor_line_set(&self, object: ObjectId, name: &str) -> bool {
        let Some(group) = self.group_id(object, "anchors") else {
            return false;
        };
        match self.property_value_ref(group, name) {
            Some(QmlValue::Bool(value)) => *value,
            Some(QmlValue::Undefined) | Some(QmlValue::Null) | None => false,
            _ => true,
        }
    }

    fn anchors_control_width(&self, object: ObjectId) -> bool {
        self.anchor_line_set(object, "fill")
            || (self.anchor_line_set(object, "left") && self.anchor_line_set(object, "right"))
    }

    fn anchors_control_height(&self, object: ObjectId) -> bool {
        self.anchor_line_set(object, "fill")
            || (self.anchor_line_set(object, "top") && self.anchor_line_set(object, "bottom"))
    }

    fn set_number(
        &mut self,
        object: ObjectId,
        name: &str,
        value: f64,
        break_binding: bool,
    ) -> bool {
        if !value.is_finite() {
            return false;
        }
        let current = self.number_property(object, name);
        if current.is_some_and(|current| (current - value).abs() <= EPSILON) {
            return false;
        }
        let Some(pid) = self.property_id(object, name) else {
            return false;
        };
        let previous = self.behavior_bypass;
        self.behavior_bypass = true;
        let updated = self.assign_named_property(
            object,
            name,
            QmlValue::Number(value),
            break_binding && !self.has_binding(object, name),
            false,
        )
        .unwrap_or(false);
        self.behavior_bypass = previous;
        let _ = pid;
        updated
    }

    fn effective_width(&self, object: ObjectId) -> f64 {
        let width = self.number_property(object, "width").unwrap_or(0.0);
        if width > 0.0 {
            width
        } else {
            self.number_property(object, "implicitWidth")
                .unwrap_or(0.0)
                .max(0.0)
        }
    }

    fn effective_height(&self, object: ObjectId) -> f64 {
        let height = self.number_property(object, "height").unwrap_or(0.0);
        if height > 0.0 {
            height
        } else {
            self.number_property(object, "implicitHeight")
                .unwrap_or(0.0)
                .max(0.0)
        }
    }

    fn apply_implicit_defaults(&mut self, object: ObjectId) -> bool {
        let mut changed = false;
        let is_root_window = self.objects.get(&object).is_some_and(|obj| {
            matches!(
                obj.type_name.as_str(),
                "PanelWindow" | "FloatingWindow" | "PopupWindow" | "ProxyWindowBase"
            )
        });
        let implicit_w = self
            .number_property(object, "implicitWidth")
            .unwrap_or(0.0)
            .max(0.0);
        let mut implicit_h = self
            .number_property(object, "implicitHeight")
            .unwrap_or(0.0)
            .max(0.0);
        let mut implicit_w = implicit_w;
        if is_root_window && (implicit_w <= 0.0 || implicit_h <= 0.0) {
            if let Some(QmlValue::Object(screen)) = self.property_value_ref(object, "screen").cloned() {
                if implicit_w <= 0.0 {
                    implicit_w = self.number_property(screen, "width").unwrap_or(0.0).max(0.0);
                }
                if implicit_h <= 0.0 {
                    implicit_h = self.number_property(screen, "height").unwrap_or(0.0).max(0.0);
                }
            }
        }
        let width = self.number_property(object, "width").unwrap_or(0.0);
        if implicit_w > 0.0
            && !self.has_binding(object, "width")
            && self.property_id(object, "width").is_some()
            && (width <= 0.0 || is_root_window)
            && (is_root_window || !self.anchors_control_width(object))
        {
            changed |= self.set_number(object, "width", implicit_w, true);
        }
        let height = self.number_property(object, "height").unwrap_or(0.0);
        if implicit_h > 0.0
            && !self.has_binding(object, "height")
            && self.property_id(object, "height").is_some()
            && (height <= 0.0 || is_root_window)
            && (is_root_window || !self.anchors_control_height(object))
        {
            changed |= self.set_number(object, "height", implicit_h, true);
        }
        changed
    }

    fn update_window_sizes(&mut self) -> bool {
        let windows: Vec<ObjectId> = self
            .objects
            .iter()
            .filter(|(_, obj)| {
                !obj.destroyed
                    && matches!(
                        obj.type_name.as_str(),
                        "PanelWindow" | "FloatingWindow" | "PopupWindow" | "ProxyWindowBase"
                    )
            })
            .map(|(id, _)| *id)
            .collect();
        let mut changed = false;
        for id in windows {
            changed |= self.apply_implicit_defaults(id);
        }
        changed
    }

    fn update_text_metrics(&mut self) -> bool {
        let ids: Vec<ObjectId> = self
            .objects
            .iter()
            .filter(|(_, obj)| !obj.destroyed && obj.type_name == "Text")
            .map(|(id, _)| *id)
            .collect();
        let mut changed = false;
        let measurer = ApproximateTextMeasurer::default();
        for id in ids {
            let text = self.string_property(id, "text").unwrap_or_default();
            let font_group = self.group_id(id, "font");
            let family = font_group
                .and_then(|group| self.string_property(group, "family"))
                .filter(|family| !family.is_empty())
                .unwrap_or_else(|| "sans-serif".to_string());
            let pixel_size = font_group
                .and_then(|group| self.number_property(group, "pixelSize"))
                .filter(|size| *size > 0.0)
                .or_else(|| {
                    font_group
                        .and_then(|group| self.number_property(group, "pointSize"))
                        .filter(|size| *size > 0.0)
                        .map(|size| size * 4.0 / 3.0)
                })
                .unwrap_or(14.0);
            let bold = font_group
                .and_then(|group| self.property_value_ref(group, "bold"))
                .is_some_and(QmlValue::is_truthy);
            let weight = font_group
                .and_then(|group| self.number_property(group, "weight"))
                .filter(|weight| (100.0..=900.0).contains(weight))
                .map(|weight| weight as u16)
                .unwrap_or(if bold { 700 } else { 400 });
            let italic = font_group
                .and_then(|group| self.property_value_ref(group, "italic"))
                .is_some_and(QmlValue::is_truthy);
            let letter_spacing = font_group
                .and_then(|group| self.number_property(group, "letterSpacing"))
                .unwrap_or(0.0) as f32;
            let word_spacing = font_group
                .and_then(|group| self.number_property(group, "wordSpacing"))
                .unwrap_or(0.0) as f32;
            let line_height_factor = self
                .number_property(id, "lineHeight")
                .filter(|factor| *factor > 0.0)
                .unwrap_or(1.0) as f32;
            let font = FontStyle {
                family,
                pixel_size: pixel_size as f32,
                weight,
                italic,
                letter_spacing,
                word_spacing,
                line_height: (pixel_size as f32 * 1.2 * line_height_factor).max(0.0),
            };
            let wrap = match self
                .number_property(id, "wrapMode")
                .unwrap_or(0.0)
                .round() as i64
            {
                1 | 3 => TextWrap::WordWrap,
                2 => TextWrap::WrapAnywhere,
                _ => TextWrap::NoWrap,
            };
            let elide = match self
                .number_property(id, "elide")
                .unwrap_or(0.0)
                .round() as i64
            {
                1 => TextElide::ElideRight,
                2 => TextElide::ElideLeft,
                3 => TextElide::ElideMiddle,
                _ => TextElide::None,
            };
            let horizontal = self
                .number_property(id, "horizontalAlignment")
                .unwrap_or(0.0)
                .round() as i64;
            let horizontal_alignment = if horizontal & 4 != 0 {
                TextAlign::Center
            } else if horizontal & 2 != 0 {
                TextAlign::Right
            } else {
                TextAlign::Left
            };
            let vertical = self
                .number_property(id, "verticalAlignment")
                .unwrap_or(0.0)
                .round() as i64;
            let vertical_alignment = if vertical & 128 != 0 {
                TextVAlign::Middle
            } else if vertical & 64 != 0 {
                TextVAlign::Bottom
            } else {
                TextVAlign::Top
            };
            let style = TextStyle {
                font,
                wrap,
                elide,
                horizontal_alignment,
                vertical_alignment,
            };
            let width = self.number_property(id, "width").unwrap_or(0.0);
            let max_width = if wrap != TextWrap::NoWrap && width > 0.0 {
                Some(width as f32)
            } else {
                None
            };
            let metrics = measure_text(&measurer, &text, &style, max_width);
            let pad_l = self.number_property(id, "leftPadding").unwrap_or(0.0);
            let pad_r = self.number_property(id, "rightPadding").unwrap_or(0.0);
            let pad_t = self.number_property(id, "topPadding").unwrap_or(0.0);
            let pad_b = self.number_property(id, "bottomPadding").unwrap_or(0.0);
            let implicit_w = metrics.width as f64 + pad_l + pad_r;
            let implicit_h = metrics.height as f64 + pad_t + pad_b;
            if self.property_id(id, "implicitWidth").is_some()
                && !self.has_binding(id, "implicitWidth")
            {
                changed |= self.set_number(id, "implicitWidth", implicit_w, true);
            }
            if self.property_id(id, "implicitHeight").is_some()
                && !self.has_binding(id, "implicitHeight")
            {
                changed |= self.set_number(id, "implicitHeight", implicit_h, true);
            }
            changed |= self.apply_implicit_defaults(id);
        }
        changed
    }

    fn layout_children(&self, container: ObjectId) -> Vec<ObjectId> {
        let Some(obj) = self.objects.get(&container) else {
            return Vec::new();
        };
        obj.children
            .iter()
            .copied()
            .filter(|child| {
                let Some(child_obj) = self.objects.get(child) else {
                    return false;
                };
                if child_obj.destroyed {
                    return false;
                }
                if matches!(
                    child_obj.builtin,
                    BuiltinKind::Timer
                        | BuiltinKind::Connections
                        | BuiltinKind::Component
                        | BuiltinKind::Binding
                        | BuiltinKind::Animation
                        | BuiltinKind::Behavior
                        | BuiltinKind::AnimationGroup
                        | BuiltinKind::ListElement
                        | BuiltinKind::Anchors
                        | BuiltinKind::ListModel
                        | BuiltinKind::Repeater
                        | BuiltinKind::Instantiator
                        | BuiltinKind::Loader
                ) && child_obj.type_name != "Loader"
                {
                    return false;
                }
                child_obj.property_index("width").is_some()
                    && child_obj.property_index("height").is_some()
                    && self.bool_property(*child, "visible", true)
            })
            .collect()
    }

    fn layout_padding(&self, container: ObjectId) -> (f64, f64, f64, f64) {
        let padding = self.number_property(container, "padding").unwrap_or(0.0);
        let left = self
            .number_property(container, "leftPadding")
            .unwrap_or(padding);
        let right = self
            .number_property(container, "rightPadding")
            .unwrap_or(padding);
        let top = self
            .number_property(container, "topPadding")
            .unwrap_or(padding);
        let bottom = self
            .number_property(container, "bottomPadding")
            .unwrap_or(padding);
        (left, top, right, bottom)
    }

    fn set_container_implicit(
        &mut self,
        container: ObjectId,
        width: f64,
        height: f64,
    ) -> bool {
        let mut changed = false;
        if self.property_id(container, "implicitWidth").is_some()
            && !self.has_binding(container, "implicitWidth")
        {
            changed |= self.set_number(container, "implicitWidth", width.max(0.0), true);
        }
        if self.property_id(container, "implicitHeight").is_some()
            && !self.has_binding(container, "implicitHeight")
        {
            changed |= self.set_number(container, "implicitHeight", height.max(0.0), true);
        }
        changed |= self.apply_implicit_defaults(container);
        changed
    }

    fn layout_child_size(&self, child: ObjectId) -> (f64, f64) {
        (self.effective_width(child), self.effective_height(child))
    }

    fn layout_attached(&self, child: ObjectId) -> LayoutAttachedValues {
        LayoutAttachedValues {
            fill_width: self
                .group_prefix_bool(child, "Layout", "fillWidth")
                .unwrap_or(false),
            fill_height: self
                .group_prefix_bool(child, "Layout", "fillHeight")
                .unwrap_or(false),
            preferred_width: self
                .group_prefix_number(child, "Layout", "preferredWidth")
                .filter(|value| *value > 0.0),
            preferred_height: self
                .group_prefix_number(child, "Layout", "preferredHeight")
                .filter(|value| *value > 0.0),
            minimum_width: self.group_prefix_number(child, "Layout", "minimumWidth"),
            maximum_width: self.group_prefix_number(child, "Layout", "maximumWidth"),
            minimum_height: self.group_prefix_number(child, "Layout", "minimumHeight"),
            maximum_height: self.group_prefix_number(child, "Layout", "maximumHeight"),
        }
    }

    fn update_layout_geometry(&mut self) -> bool {
        let mut ids: Vec<(usize, ObjectId)> = Vec::new();
        for (&id, obj) in &self.objects {
            if obj.destroyed {
                continue;
            }
            if !matches!(
                obj.type_name.as_str(),
                "Row" | "Column" | "Grid" | "Flow"
                    | "RowLayout" | "ColumnLayout" | "GridLayout"
            ) {
                continue;
            }
            let mut depth = 0usize;
            let mut cursor = obj.parent;
            while let Some(parent) = cursor {
                depth += 1;
                cursor = self.objects.get(&parent).and_then(|o| o.parent);
                if depth > 1024 {
                    break;
                }
            }
            ids.push((depth, id));
        }
        ids.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1 .0.cmp(&b.1 .0)));
        let mut changed = false;
        for (_, container) in ids {
            let Some(obj) = self.objects.get(&container) else {
                continue;
            };
            let kind = obj.type_name.clone();
            let children = self.layout_children(container);
            let spacing = self.number_property(container, "spacing").unwrap_or(0.0);
            let column_spacing = self
                .number_property(container, "columnSpacing")
                .filter(|value| *value > 0.0)
                .unwrap_or(spacing);
            let row_spacing = self
                .number_property(container, "rowSpacing")
                .filter(|value| *value > 0.0)
                .unwrap_or(spacing);
            let (pad_l, pad_t, pad_r, pad_b) = self.layout_padding(container);
            let mut sizes: Vec<(f64, f64)> = children
                .iter()
                .map(|child| self.layout_child_size(*child))
                .collect();
            if children.is_empty() {
                changed |= self.set_container_implicit(
                    container,
                    pad_l + pad_r,
                    pad_t + pad_b,
                );
                continue;
            }
            match kind.as_str() {
                "Row" => {
                    let total_w = sizes.iter().map(|(w, _)| *w).sum::<f64>()
                        + spacing * (children.len().saturating_sub(1)) as f64;
                    let max_h = sizes
                        .iter()
                        .map(|(_, h)| *h)
                        .fold(0.0f64, f64::max);
                    changed |= self.set_container_implicit(
                        container,
                        pad_l + total_w + pad_r,
                        pad_t + max_h + pad_b,
                    );
                    let mut cursor = pad_l;
                    for (child, (width, _)) in children.iter().zip(&sizes) {
                        changed |= self.set_number(*child, "x", cursor, true);
                        changed |= self.set_number(*child, "y", pad_t, true);
                        cursor += *width + spacing;
                    }
                }
                "Column" => {
                    let max_w = sizes
                        .iter()
                        .map(|(w, _)| *w)
                        .fold(0.0f64, f64::max);
                    let total_h = sizes.iter().map(|(_, h)| *h).sum::<f64>()
                        + spacing * (children.len().saturating_sub(1)) as f64;
                    changed |= self.set_container_implicit(
                        container,
                        pad_l + max_w + pad_r,
                        pad_t + total_h + pad_b,
                    );
                    let mut cursor = pad_t;
                    for (child, (_, height)) in children.iter().zip(&sizes) {
                        changed |= self.set_number(*child, "x", pad_l, true);
                        changed |= self.set_number(*child, "y", cursor, true);
                        cursor += *height + spacing;
                    }
                }
                "RowLayout" | "ColumnLayout" => {
                    let horizontal = kind == "RowLayout";
                    let attached: Vec<LayoutAttachedValues> =
                        children.iter().map(|child| self.layout_attached(*child)).collect();
                    for (index, child) in children.iter().enumerate() {
                        let info = &attached[index];
                        if let Some(pref) = info.preferred_width {
                            if !self.has_binding(*child, "width") {
                                let width = pref
                                    .max(info.minimum_width.unwrap_or(0.0))
                                    .min(info.maximum_width.unwrap_or(f64::INFINITY));
                                changed |= self.set_number(*child, "width", width, true);
                            }
                        }
                        if let Some(pref) = info.preferred_height {
                            if !self.has_binding(*child, "height") {
                                let height = pref
                                    .max(info.minimum_height.unwrap_or(0.0))
                                    .min(info.maximum_height.unwrap_or(f64::INFINITY));
                                changed |= self.set_number(*child, "height", height, true);
                            }
                        }
                    }
                    sizes = children
                        .iter()
                        .map(|child| self.layout_child_size(*child))
                        .collect();
                    if horizontal {
                        let total_w = sizes.iter().map(|(w, _)| *w).sum::<f64>()
                            + spacing * (children.len().saturating_sub(1)) as f64;
                        let max_h = sizes
                            .iter()
                            .map(|(_, h)| *h)
                            .fold(0.0f64, f64::max);
                        changed |= self.set_container_implicit(
                            container,
                            pad_l + total_w + pad_r,
                            pad_t + max_h + pad_b,
                        );
                        let available = self.number_property(container, "width").unwrap_or(0.0);
                        let inner_width = if available > 0.0 {
                            (available - pad_l - pad_r - spacing * children.len().saturating_sub(1) as f64)
                                .max(0.0)
                        } else {
                            total_w
                        };
                        let fill_width = attached
                            .iter()
                            .map(|info| info.fill_width)
                            .filter(|value| *value)
                            .count();
                        let base_total = sizes.iter().map(|(w, _)| *w).sum::<f64>();
                        let extra = (inner_width - base_total).max(0.0);
                        let share = if fill_width > 0 {
                            extra / fill_width as f64
                        } else {
                            0.0
                        };
                        let inner_height = self
                            .number_property(container, "height")
                            .unwrap_or(0.0);
                        let mut cursor = pad_l;
                        for (index, child) in children.iter().enumerate() {
                            let (mut width, height) = sizes[index];
                            if attached[index].fill_width {
                                width += share;
                                if !self.has_binding(*child, "width") {
                                    changed |= self.set_number(*child, "width", width, true);
                                }
                            }
                            let mut y = pad_t;
                            if inner_height > 0.0 && attached[index].fill_height {
                                let target_h = (inner_height - pad_t - pad_b).max(0.0);
                                if !self.has_binding(*child, "height") {
                                    changed |= self.set_number(*child, "height", target_h, true);
                                }
                            } else if inner_height > 0.0 {
                                y += ((inner_height - pad_t - pad_b - height) * 0.5).max(0.0);
                            }
                            changed |= self.set_number(*child, "x", cursor, true);
                            changed |= self.set_number(*child, "y", y, true);
                            cursor += width + spacing;
                        }
                    } else {
                        let max_w = sizes
                            .iter()
                            .map(|(w, _)| *w)
                            .fold(0.0f64, f64::max);
                        let total_h = sizes.iter().map(|(_, h)| *h).sum::<f64>()
                            + spacing * (children.len().saturating_sub(1)) as f64;
                        changed |= self.set_container_implicit(
                            container,
                            pad_l + max_w + pad_r,
                            pad_t + total_h + pad_b,
                        );
                        let available = self.number_property(container, "height").unwrap_or(0.0);
                        let inner_height = if available > 0.0 {
                            (available
                                - pad_t
                                - pad_b
                                - spacing * children.len().saturating_sub(1) as f64)
                                .max(0.0)
                        } else {
                            total_h
                        };
                        let fill_height = attached
                            .iter()
                            .map(|info| info.fill_height)
                            .filter(|value| *value)
                            .count();
                        let base_total = sizes.iter().map(|(_, h)| *h).sum::<f64>();
                        let extra = (inner_height - base_total).max(0.0);
                        let share = if fill_height > 0 {
                            extra / fill_height as f64
                        } else {
                            0.0
                        };
                        let inner_width = self
                            .number_property(container, "width")
                            .unwrap_or(0.0);
                        let mut cursor = pad_t;
                        for (index, child) in children.iter().enumerate() {
                            let (width, mut height) = sizes[index];
                            if attached[index].fill_height {
                                height += share;
                                if !self.has_binding(*child, "height") {
                                    changed |= self.set_number(*child, "height", height, true);
                                }
                            }
                            let mut x = pad_l;
                            if inner_width > 0.0 && attached[index].fill_width {
                                let target_w = (inner_width - pad_l - pad_r).max(0.0);
                                if !self.has_binding(*child, "width") {
                                    changed |= self.set_number(*child, "width", target_w, true);
                                }
                            } else if inner_width > 0.0 {
                                x += ((inner_width - pad_l - pad_r - width) * 0.5).max(0.0);
                            }
                            changed |= self.set_number(*child, "x", x, true);
                            changed |= self.set_number(*child, "y", cursor, true);
                            cursor += height + spacing;
                        }
                    }
                }
                "Grid" => {
                    let columns = self
                        .number_property(container, "columns")
                        .unwrap_or(4.0)
                        .max(1.0) as usize;
                    let columns = columns.min(children.len().max(1));
                    let rows = children.len().div_ceil(columns);
                    let mut col_widths = vec![0.0f64; columns];
                    let mut row_heights = vec![0.0f64; rows.max(1)];
                    for (index, (width, height)) in sizes.iter().enumerate() {
                        let col = index % columns;
                        let row = index / columns;
                        col_widths[col] = col_widths[col].max(*width);
                        row_heights[row] = row_heights[row].max(*height);
                    }
                    let total_w = col_widths.iter().sum::<f64>()
                        + column_spacing * columns.saturating_sub(1) as f64;
                    let total_h = row_heights.iter().sum::<f64>()
                        + row_spacing * rows.saturating_sub(1) as f64;
                    changed |= self.set_container_implicit(
                        container,
                        pad_l + total_w + pad_r,
                        pad_t + total_h + pad_b,
                    );
                    for (index, child) in children.iter().enumerate() {
                        let col = index % columns;
                        let row = index / columns;
                        let x = pad_l
                            + col_widths[..col].iter().sum::<f64>()
                            + column_spacing * col as f64;
                        let y = pad_t
                            + row_heights[..row].iter().sum::<f64>()
                            + row_spacing * row as f64;
                        changed |= self.set_number(*child, "x", x, true);
                        changed |= self.set_number(*child, "y", y, true);
                    }
                }
                "Flow" => {
                    let flow = self
                        .number_property(container, "flow")
                        .unwrap_or(0.0)
                        .round() as i64;
                    let available_width = self.number_property(container, "width").unwrap_or(0.0);
                    let max_width = if available_width > 0.0 {
                        available_width - pad_l - pad_r
                    } else {
                        f64::INFINITY
                    };
                    let vertical = flow == 1;
                    if vertical {
                        let max_h = self
                            .number_property(container, "height")
                            .unwrap_or(0.0)
                            - pad_t
                            - pad_b;
                        let limit = if max_h > 0.0 { max_h } else { f64::INFINITY };
                        let mut x = pad_l;
                        let mut y = pad_t;
                        let mut col_width = 0.0f64;
                        let mut total_h = pad_t;
                        for (child, (width, height)) in children.iter().zip(&sizes) {
                            if y > pad_t && y + *height > pad_t + limit {
                                x += col_width + spacing;
                                y = pad_t;
                                col_width = 0.0;
                            }
                            changed |= self.set_number(*child, "x", x, true);
                            changed |= self.set_number(*child, "y", y, true);
                            y += *height + spacing;
                            col_width = col_width.max(*width);
                            total_h = total_h.max(y);
                        }
                        changed |= self.set_container_implicit(
                            container,
                            pad_l + x + col_width + pad_r,
                            total_h - spacing + pad_b,
                        );
                    } else {
                        let mut x = pad_l;
                        let mut y = pad_t;
                        let mut row_height = 0.0f64;
                        for (child, (width, height)) in children.iter().zip(&sizes) {
                            if x > pad_l && x + *width > pad_l + max_width {
                                x = pad_l;
                                y += row_height + spacing;
                                row_height = 0.0;
                            }
                            changed |= self.set_number(*child, "x", x, true);
                            changed |= self.set_number(*child, "y", y, true);
                            x += *width + spacing;
                            row_height = row_height.max(*height);
                        }
                        let content_w = if max_width.is_finite() {
                            max_width
                        } else {
                            x - spacing
                        };
                        changed |= self.set_container_implicit(
                            container,
                            pad_l + content_w + pad_r,
                            pad_t + y + row_height + pad_b,
                        );
                    }
                }
                "GridLayout" => {
                    let columns = self
                        .number_property(container, "columns")
                        .unwrap_or(0.0)
                        .max(1.0) as usize;
                    let columns = columns.min(children.len().max(1));
                    let rows = children.len().div_ceil(columns);
                    let mut col_widths = vec![0.0f64; columns];
                    let mut row_heights = vec![0.0f64; rows.max(1)];
                    for (index, (width, height)) in sizes.iter().enumerate() {
                        let col = index % columns;
                        let row = index / columns;
                        col_widths[col] = col_widths[col].max(*width);
                        row_heights[row] = row_heights[row].max(*height);
                    }
                    let total_w = col_widths.iter().sum::<f64>()
                        + column_spacing * columns.saturating_sub(1) as f64;
                    let total_h = row_heights.iter().sum::<f64>()
                        + row_spacing * rows.saturating_sub(1) as f64;
                    changed |= self.set_container_implicit(
                        container,
                        pad_l + total_w + pad_r,
                        pad_t + total_h + pad_b,
                    );
                    for (index, child) in children.iter().enumerate() {
                        let col = index % columns;
                        let row = index / columns;
                        let x = pad_l
                            + col_widths[..col].iter().sum::<f64>()
                            + column_spacing * col as f64;
                        let y = pad_t
                            + row_heights[..row].iter().sum::<f64>()
                            + row_spacing * row as f64;
                        changed |= self.set_number(*child, "x", x, true);
                        changed |= self.set_number(*child, "y", y, true);
                    }
                }
                _ => {}
            }
        }
        changed
    }

    fn update_view_geometry(&mut self) -> bool {
        let views: Vec<ObjectId> = self
            .objects
            .iter()
            .filter(|(_, obj)| {
                !obj.destroyed
                    && matches!(obj.builtin, BuiltinKind::ListView | BuiltinKind::GridView)
            })
            .map(|(id, _)| *id)
            .collect();
        let mut changed = false;
        for view in views {
            let Some(obj) = self.objects.get(&view) else {
                continue;
            };
            let is_grid = obj.builtin == BuiltinKind::GridView;
            let items = self
                .container_instances
                .get(&view)
                .cloned()
                .unwrap_or_default();
            let spacing = self.number_property(view, "spacing").unwrap_or(0.0).max(0.0);
            let view_width = self.number_property(view, "width").unwrap_or(0.0).max(0.0);
            let view_height = self.number_property(view, "height").unwrap_or(0.0).max(0.0);
            if is_grid {
                let cell_width = self
                    .number_property(view, "cellWidth")
                    .unwrap_or(100.0)
                    .max(0.0);
                let cell_height = self
                    .number_property(view, "cellHeight")
                    .unwrap_or(100.0)
                    .max(0.0);
                let flow = self
                    .number_property(view, "flow")
                    .unwrap_or(0.0)
                    .round() as i64;
                let count = items.len();
                let columns = if flow == 1 && view_height > 0.0 && cell_height + spacing > 0.0 {
                    (((view_height + spacing) / (cell_height + spacing)).floor() as usize).max(1)
                } else if view_width > 0.0 && cell_width + spacing > 0.0 {
                    (((view_width + spacing) / (cell_width + spacing)).floor() as usize).max(1)
                } else {
                    1
                };
                let rows = if flow == 1 && view_height > 0.0 && cell_height + spacing > 0.0 {
                    (((view_height + spacing) / (cell_height + spacing)).floor() as usize).max(1)
                } else if count > 0 {
                    count.div_ceil(columns)
                } else {
                    0
                };
                let total_cols = if flow == 1 && rows > 0 {
                    count.div_ceil(rows).max(1)
                } else {
                    columns.min(count.max(1))
                };
                let total_rows = if flow == 1 && rows > 0 {
                    count.div_ceil(total_cols).max(1)
                } else {
                    count.div_ceil(columns).max(1)
                };
                for (index, child) in items.iter().enumerate() {
                    let (row, col) = if flow == 1 && rows > 0 {
                        (index % rows.max(1), index / rows.max(1))
                    } else {
                        (index / columns.max(1), index % columns.max(1))
                    };
                    let x = col as f64 * (cell_width + spacing);
                    let y = row as f64 * (cell_height + spacing);
                    changed |= self.set_number(*child, "x", x, true);
                    changed |= self.set_number(*child, "y", y, true);
                }
                let content_width = if count == 0 {
                    0.0
                } else {
                    total_cols.max(1) as f64 * cell_width
                        + total_cols.saturating_sub(1) as f64 * spacing
                };
                let content_height = if count == 0 {
                    0.0
                } else {
                    total_rows.max(1) as f64 * cell_height
                        + total_rows.saturating_sub(1) as f64 * spacing
                };
                changed |= self.set_number(view, "contentWidth", content_width, true);
                changed |= self.set_number(view, "contentHeight", content_height, true);
                let max_x = (content_width - view_width).max(0.0);
                let max_y = (content_height - view_height).max(0.0);
                let old_x = self.number_property(view, "contentX").unwrap_or(0.0);
                let old_y = self.number_property(view, "contentY").unwrap_or(0.0);
                changed |= self.set_number(view, "contentX", old_x.clamp(0.0, max_x), true);
                changed |= self.set_number(view, "contentY", old_y.clamp(0.0, max_y), true);
                continue;
            }
            let horizontal = self
                .number_property(view, "orientation")
                .unwrap_or(0.0)
                .round() as i64
                == 1;
            let mut cursor = 0.0f64;
            let mut max_cross = 0.0f64;
            for child in &items {
                let extent = if horizontal {
                    self.effective_width(*child)
                } else {
                    self.effective_height(*child)
                }
                .max(0.0);
                let cross = if horizontal {
                    self.effective_height(*child)
                } else {
                    self.effective_width(*child)
                }
                .max(0.0);
                if horizontal {
                    changed |= self.set_number(*child, "x", cursor, true);
                    changed |= self.set_number(*child, "y", 0.0, true);
                } else {
                    changed |= self.set_number(*child, "x", 0.0, true);
                    changed |= self.set_number(*child, "y", cursor, true);
                }
                cursor += extent + spacing;
                max_cross = max_cross.max(cross);
            }
            let total = if items.is_empty() {
                0.0
            } else {
                (cursor - spacing).max(0.0)
            };
            let (content_width, content_height) = if horizontal {
                (total, max_cross.max(view_height))
            } else {
                (max_cross.max(view_width), total)
            };
            changed |= self.set_number(view, "contentWidth", content_width, true);
            changed |= self.set_number(view, "contentHeight", content_height, true);
            let max_x = (content_width - view_width).max(0.0);
            let max_y = (content_height - view_height).max(0.0);
            let old_x = self.number_property(view, "contentX").unwrap_or(0.0);
            let old_y = self.number_property(view, "contentY").unwrap_or(0.0);
            changed |= self.set_number(view, "contentX", old_x.clamp(0.0, max_x), true);
            changed |= self.set_number(view, "contentY", old_y.clamp(0.0, max_y), true);
        }
        changed
    }

    fn parse_anchor_target(&self, owner: ObjectId, value: &QmlValue) -> Option<(ObjectId, Option<String>)> {
        match value {
            QmlValue::Object(target) => Some((*target, None)),
            QmlValue::String(text) if text.starts_with(ANCHOR_PREFIX) => {
                let rest = &text[ANCHOR_PREFIX.len()..];
                let (id, line) = rest.split_once(':')?;
                let id = id.parse::<u64>().ok()?;
                Some((ObjectId(id), Some(line.to_string())))
            }
            QmlValue::Bool(true) => self
                .objects
                .get(&owner)
                .and_then(|obj| obj.parent)
                .map(|parent| (parent, None)),
            _ => None,
        }
    }

    fn anchor_line_target(
        &self,
        owner: ObjectId,
        value: &QmlValue,
        default_line: &str,
    ) -> Option<(ObjectId, String)> {
        match value {
            QmlValue::Bool(false) | QmlValue::Undefined | QmlValue::Null => None,
            _ => {
                let (target, line) = self.parse_anchor_target(owner, value)?;
                Some((target, line.unwrap_or_else(|| default_line.to_string())))
            }
        }
    }

    fn anchor_line_coord(
        &self,
        owner: ObjectId,
        target: ObjectId,
        line: &str,
    ) -> Option<f64> {
        let parent = self.objects.get(&owner).and_then(|obj| obj.parent);
        let parent_is_target = parent == Some(target);
        match line {
            "left" => Some(if parent_is_target {
                0.0
            } else {
                self.number_property(target, "x").unwrap_or(0.0)
            }),
            "right" => Some(if parent_is_target {
                self.effective_width(target)
            } else {
                self.number_property(target, "x").unwrap_or(0.0)
                    + self.effective_width(target)
            }),
            "horizontalCenter" => Some(if parent_is_target {
                self.effective_width(target) * 0.5
            } else {
                self.number_property(target, "x").unwrap_or(0.0)
                    + self.effective_width(target) * 0.5
            }),
            "top" => Some(if parent_is_target {
                0.0
            } else {
                self.number_property(target, "y").unwrap_or(0.0)
            }),
            "bottom" => Some(if parent_is_target {
                self.effective_height(target)
            } else {
                self.number_property(target, "y").unwrap_or(0.0)
                    + self.effective_height(target)
            }),
            "verticalCenter" => Some(if parent_is_target {
                self.effective_height(target) * 0.5
            } else {
                self.number_property(target, "y").unwrap_or(0.0)
                    + self.effective_height(target) * 0.5
            }),
            "baseline" => Some(if parent_is_target {
                self.effective_height(target) * 0.8
            } else {
                self.number_property(target, "y").unwrap_or(0.0)
                    + self.effective_height(target) * 0.8
            }),
            _ => None,
        }
    }

    fn resolve_anchors_geometry(&mut self) -> bool {
        let mut owners: Vec<ObjectId> = self
            .group_objects
            .keys()
            .filter(|(_, prefix)| prefix == "anchors")
            .map(|(owner, _)| *owner)
            .filter(|owner| {
                self.objects.get(owner).is_some_and(|obj| {
                    if obj.destroyed
                        || matches!(
                            obj.type_name.as_str(),
                            "PanelWindow" | "FloatingWindow" | "PopupWindow" | "ProxyWindowBase"
                        )
                        || obj.property_index("width").is_none()
                        || obj.property_index("height").is_none()
                    {
                        return false;
                    }
                    let parent_is_layout = obj
                        .parent
                        .and_then(|parent| self.objects.get(&parent))
                        .is_some_and(|parent| {
                            matches!(
                                parent.type_name.as_str(),
                                "Row" | "Column" | "Grid" | "Flow"
                                    | "RowLayout" | "ColumnLayout" | "GridLayout"
                            )
                        });
                    !parent_is_layout
                })
            })
            .collect();
        owners.sort_by_key(|id| id.0);
        let mut changed = false;
        for _ in 0..4 {
            let mut pass_changed = false;
            for owner in &owners {
                pass_changed |= self.apply_anchor_geometry_full(*owner);
            }
            changed |= pass_changed;
            if !pass_changed {
                break;
            }
        }
        changed
    }

    fn apply_anchor_geometry_full(&mut self, owner: ObjectId) -> bool {
        let Some(group) = self.group_id(owner, "anchors") else {
            return false;
        };
        let Some(parent) = self.objects.get(&owner).and_then(|obj| obj.parent) else {
            return false;
        };
        let get = |name: &str| self.property_value_ref(group, name).cloned();
        let fill = get("fill");
        let center = get("centerIn");
        let left = get("left");
        let right = get("right");
        let top = get("top");
        let bottom = get("bottom");
        let hcenter = get("horizontalCenter");
        let vcenter = get("verticalCenter");
        let baseline = get("baseline");
        let margins = self.number_property(group, "margins").unwrap_or(0.0);
        let individual_margin = |name: &str| -> f64 {
            let value = self.number_property(group, name).unwrap_or(0.0);
            if value == 0.0 {
                margins
            } else {
                value
            }
        };
        let left_margin = individual_margin("leftMargin");
        let right_margin = individual_margin("rightMargin");
        let top_margin = individual_margin("topMargin");
        let bottom_margin = individual_margin("bottomMargin");
        let left_offset = self.number_property(group, "leftOffset").unwrap_or(0.0);
        let right_offset = self.number_property(group, "rightOffset").unwrap_or(0.0);
        let top_offset = self.number_property(group, "topOffset").unwrap_or(0.0);
        let bottom_offset = self.number_property(group, "bottomOffset").unwrap_or(0.0);
        let hcenter_offset = self
            .number_property(group, "horizontalCenterOffset")
            .unwrap_or(0.0);
        let vcenter_offset = self
            .number_property(group, "verticalCenterOffset")
            .unwrap_or(0.0);
        let baseline_offset = self.number_property(group, "baselineOffset").unwrap_or(0.0);

        let fill_target = fill
            .as_ref()
            .and_then(|value| self.parse_anchor_target(owner, value))
            .map(|(target, _)| target);
        let center_target = center
            .as_ref()
            .and_then(|value| self.parse_anchor_target(owner, value))
            .map(|(target, _)| target);

        let left_line = match left.as_ref().and_then(|value| {
            self.anchor_line_target(owner, value, "left")
        }) {
            Some(line) => Some(line),
            None => fill_target.map(|target| (target, "left".to_string())),
        };
        let right_line = match right.as_ref().and_then(|value| {
            self.anchor_line_target(owner, value, "right")
        }) {
            Some(line) => Some(line),
            None => fill_target.map(|target| (target, "right".to_string())),
        };
        let top_line = match top.as_ref().and_then(|value| {
            self.anchor_line_target(owner, value, "top")
        }) {
            Some(line) => Some(line),
            None => fill_target.map(|target| (target, "top".to_string())),
        };
        let bottom_line = match bottom.as_ref().and_then(|value| {
            self.anchor_line_target(owner, value, "bottom")
        }) {
            Some(line) => Some(line),
            None => fill_target.map(|target| (target, "bottom".to_string())),
        };
        let hcenter_line = match hcenter.as_ref().and_then(|value| {
            self.anchor_line_target(owner, value, "horizontalCenter")
        }) {
            Some(line) => Some(line),
            None => center_target.map(|target| (target, "horizontalCenter".to_string())),
        };
        let vcenter_line = match vcenter.as_ref().and_then(|value| {
            self.anchor_line_target(owner, value, "verticalCenter")
        }) {
            Some(line) => Some(line),
            None => center_target.map(|target| (target, "verticalCenter".to_string())),
        };
        let baseline_line = baseline
            .as_ref()
            .and_then(|value| self.anchor_line_target(owner, value, "baseline"));

        let left_coord = left_line.as_ref().and_then(|(target, line)| {
            self.anchor_line_coord(owner, *target, line)
        });
        let right_coord = right_line.as_ref().and_then(|(target, line)| {
            self.anchor_line_coord(owner, *target, line)
        });
        let top_coord = top_line.as_ref().and_then(|(target, line)| {
            self.anchor_line_coord(owner, *target, line)
        });
        let bottom_coord = bottom_line.as_ref().and_then(|(target, line)| {
            self.anchor_line_coord(owner, *target, line)
        });
        let hcenter_coord = hcenter_line.as_ref().and_then(|(target, line)| {
            self.anchor_line_coord(owner, *target, line)
        });
        let vcenter_coord = vcenter_line.as_ref().and_then(|(target, line)| {
            self.anchor_line_coord(owner, *target, line)
        });
        let baseline_coord = baseline_line.as_ref().and_then(|(target, line)| {
            self.anchor_line_coord(owner, *target, line)
        });

        let current_x = self.number_property(owner, "x").unwrap_or(0.0);
        let current_y = self.number_property(owner, "y").unwrap_or(0.0);
        let current_w = self.effective_width(owner);
        let current_h = self.effective_height(owner);
        let mut changed = false;

        let horizontal = if let (Some(left), Some(right)) = (left_coord, right_coord) {
            let x = left + left_margin + left_offset;
            let width = (right - right_margin + right_offset - x).max(0.0);
            Some((x, Some(width)))
        } else if let Some(center) = hcenter_coord {
            Some((center + hcenter_offset - current_w * 0.5, None))
        } else if let Some(left) = left_coord {
            Some((left + left_margin + left_offset, None))
        } else if let Some(right) = right_coord {
            Some((right - right_margin + right_offset - current_w, None))
        } else {
            None
        };
        if let Some((x, width)) = horizontal {
            if (x - current_x).abs() > EPSILON {
                changed |= self.set_number(owner, "x", x, false);
            }
            if let Some(width) = width {
                changed |= self.set_number(owner, "width", width, false);
            }
        }
        let vertical = if let (Some(top), Some(bottom)) = (top_coord, bottom_coord) {
            let y = top + top_margin + top_offset;
            let height = (bottom - bottom_margin + bottom_offset - y).max(0.0);
            Some((y, Some(height)))
        } else if let Some(center) = vcenter_coord {
            Some((center + vcenter_offset - current_h * 0.5, None))
        } else if let Some(base) = baseline_coord {
            Some((base + baseline_offset - current_h * 0.8, None))
        } else if let Some(top) = top_coord {
            Some((top + top_margin + top_offset, None))
        } else if let Some(bottom) = bottom_coord {
            Some((bottom - bottom_margin + bottom_offset - current_h, None))
        } else {
            None
        };
        if let Some((y, height)) = vertical {
            if (y - current_y).abs() > EPSILON {
                changed |= self.set_number(owner, "y", y, false);
            }
            if let Some(height) = height {
                changed |= self.set_number(owner, "height", height, false);
            }
        }
        let _ = parent;
        changed
    }
}

#[derive(Clone, Copy, Default)]
struct LayoutAttachedValues {
    fill_width: bool,
    fill_height: bool,
    preferred_width: Option<f64>,
    preferred_height: Option<f64>,
    minimum_width: Option<f64>,
    maximum_width: Option<f64>,
    minimum_height: Option<f64>,
    maximum_height: Option<f64>,
}
