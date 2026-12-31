// SPDX-License-Identifier: AGPL-3.0-only
//! Stable-arena QtQuick-like item tree.
//!
//! [`ItemArena`] owns every [`Item`] behind a stable [`ItemId`], manages the
//! parent/children/default-`data` relationships, dynamic properties, core
//! geometry/visual flags, transforms and dirty scheduling.

use crate::anchors::Anchors;
use crate::geometry::{approx_eq, Affine2D, Point, Rect};
use crate::input::InputMask;
use crate::layout::{LayoutAttached, LayoutParams};
use crate::value::{Color, QuickValue};
use std::collections::BTreeMap;

/// Stable identifier of an item in an [`ItemArena`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ItemId(pub u32);

impl ItemId {
    pub const fn index(self) -> usize {
        self.0 as usize
    }
}

/// Errors returned by structural tree operations.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ItemError {
    NotFound,
    /// Reparenting would create a parent cycle.
    Cycle,
}

/// Dirty flags used to schedule geometry/property updates.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DirtyFlags(pub u8);

impl DirtyFlags {
    pub const NONE: DirtyFlags = DirtyFlags(0);
    pub const GEOMETRY: DirtyFlags = DirtyFlags(1 << 0);
    pub const TRANSFORM: DirtyFlags = DirtyFlags(1 << 1);
    pub const CHILDREN: DirtyFlags = DirtyFlags(1 << 2);
    pub const PROPERTY: DirtyFlags = DirtyFlags(1 << 3);
    pub const ALL: DirtyFlags = DirtyFlags(0x0f);

    pub const fn bits(self) -> u8 {
        self.0
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub const fn contains(self, other: DirtyFlags) -> bool {
        (self.0 & other.0) == other.0
    }

    pub fn insert(&mut self, other: DirtyFlags) {
        self.0 |= other.0;
    }

    pub fn remove(&mut self, other: DirtyFlags) {
        self.0 &= !other.0;
    }

    pub fn union(self, other: DirtyFlags) -> DirtyFlags {
        DirtyFlags(self.0 | other.0)
    }
}

impl std::ops::BitOr for DirtyFlags {
    type Output = DirtyFlags;
    fn bitor(self, rhs: DirtyFlags) -> DirtyFlags {
        DirtyFlags(self.0 | rhs.0)
    }
}

/// Origin around which `rotation` and `scale` are applied.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum TransformOrigin {
    TopLeft,
    Top,
    TopRight,
    Left,
    #[default]
    Center,
    Right,
    BottomLeft,
    Bottom,
    BottomRight,
    /// Pixel offset from the item's top-left corner.
    Custom { x: f32, y: f32 },
}

impl TransformOrigin {
    pub fn point_for(self, width: f32, height: f32) -> Point {
        let cx = width * 0.5;
        let cy = height * 0.5;
        match self {
            TransformOrigin::TopLeft => Point::new(0.0, 0.0),
            TransformOrigin::Top => Point::new(cx, 0.0),
            TransformOrigin::TopRight => Point::new(width, 0.0),
            TransformOrigin::Left => Point::new(0.0, cy),
            TransformOrigin::Center => Point::new(cx, cy),
            TransformOrigin::Right => Point::new(width, cy),
            TransformOrigin::BottomLeft => Point::new(0.0, height),
            TransformOrigin::Bottom => Point::new(cx, height),
            TransformOrigin::BottomRight => Point::new(width, height),
            TransformOrigin::Custom { x, y } => Point::new(x, y),
        }
    }

    pub fn parse(name: &str) -> Option<TransformOrigin> {
        match name {
            "TopLeft" => Some(TransformOrigin::TopLeft),
            "Top" => Some(TransformOrigin::Top),
            "TopRight" => Some(TransformOrigin::TopRight),
            "Left" => Some(TransformOrigin::Left),
            "Center" => Some(TransformOrigin::Center),
            "Right" => Some(TransformOrigin::Right),
            "BottomLeft" => Some(TransformOrigin::BottomLeft),
            "Bottom" => Some(TransformOrigin::Bottom),
            "BottomRight" => Some(TransformOrigin::BottomRight),
            _ => None,
        }
    }
}

/// A transform in an item's `transform` list.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Transform {
    Translate { x: f32, y: f32 },
    Scale {
        x: f32,
        y: f32,
        origin_x: f32,
        origin_y: f32,
    },
    Rotation {
        angle: f32,
        origin_x: f32,
        origin_y: f32,
    },
    Matrix(Affine2D),
}

impl Transform {
    pub const fn translate(x: f32, y: f32) -> Self {
        Transform::Translate { x, y }
    }

    pub const fn scale(x: f32, y: f32) -> Self {
        Transform::Scale {
            x,
            y,
            origin_x: 0.0,
            origin_y: 0.0,
        }
    }

    pub const fn scale_at(x: f32, y: f32, origin_x: f32, origin_y: f32) -> Self {
        Transform::Scale {
            x,
            y,
            origin_x,
            origin_y,
        }
    }

    pub const fn rotation(angle: f32) -> Self {
        Transform::Rotation {
            angle,
            origin_x: 0.0,
            origin_y: 0.0,
        }
    }

    pub const fn rotation_at(angle: f32, origin_x: f32, origin_y: f32) -> Self {
        Transform::Rotation {
            angle,
            origin_x,
            origin_y,
        }
    }

    pub const fn matrix(matrix: Affine2D) -> Self {
        Transform::Matrix(matrix)
    }

    pub fn to_affine(self) -> Affine2D {
        match self {
            Transform::Translate { x, y } => Affine2D::translate(x, y),
            Transform::Scale {
                x,
                y,
                origin_x,
                origin_y,
            } => Affine2D::scale_about(x, y, origin_x, origin_y),
            Transform::Rotation {
                angle,
                origin_x,
                origin_y,
            } => Affine2D::rotate_about(angle, origin_x, origin_y),
            Transform::Matrix(m) => m,
        }
    }
}

/// One item in the Quick scene tree.
#[derive(Clone, Debug)]
pub struct Item {
    id: ItemId,
    type_name: String,
    parent: Option<ItemId>,
    children: Vec<ItemId>,
    /// Non-item values appended to the default `data` property.
    data_resources: Vec<QuickValue>,
    props: BTreeMap<String, QuickValue>,

    // Core geometry.
    pub(crate) x: f32,
    pub(crate) y: f32,
    pub(crate) width: f32,
    pub(crate) height: f32,
    pub(crate) implicit_width: f32,
    pub(crate) implicit_height: f32,
    pub(crate) min_width: f32,
    pub(crate) max_width: f32,
    pub(crate) min_height: f32,
    pub(crate) max_height: f32,
    pub(crate) width_explicit: bool,
    pub(crate) height_explicit: bool,

    // Visual / interaction flags.
    pub visible: bool,
    pub enabled: bool,
    pub clip: bool,
    pub opacity: f32,
    pub z: f32,

    // Transforms.
    pub transform_origin: TransformOrigin,
    pub rotation: f32,
    pub scale: f32,
    pub transforms: Vec<Transform>,
    /// Baseline position relative to the item's top edge (used by
    /// `anchors.baseline`).
    pub baseline: f32,

    // Attached configuration.
    pub anchors: Anchors,
    pub layout: LayoutAttached,
    pub layout_params: LayoutParams,
    pub input_mask: InputMask,

    dirty: DirtyFlags,
}

impl Item {
    fn new(id: ItemId, type_name: String) -> Self {
        Self {
            id,
            type_name,
            parent: None,
            children: Vec::new(),
            data_resources: Vec::new(),
            props: BTreeMap::new(),
            x: 0.0,
            y: 0.0,
            width: 0.0,
            height: 0.0,
            implicit_width: 0.0,
            implicit_height: 0.0,
            min_width: 0.0,
            max_width: f32::INFINITY,
            min_height: 0.0,
            max_height: f32::INFINITY,
            width_explicit: false,
            height_explicit: false,
            visible: true,
            enabled: true,
            clip: false,
            opacity: 1.0,
            z: 0.0,
            transform_origin: TransformOrigin::Center,
            rotation: 0.0,
            scale: 1.0,
            transforms: Vec::new(),
            baseline: 0.0,
            anchors: Anchors::default(),
            layout: LayoutAttached::default(),
            layout_params: LayoutParams::default(),
            input_mask: InputMask::default(),
            dirty: DirtyFlags::NONE,
        }
    }

    pub fn id(&self) -> ItemId {
        self.id
    }

    pub fn type_name(&self) -> &str {
        &self.type_name
    }

    pub fn parent(&self) -> Option<ItemId> {
        self.parent
    }

    pub fn children(&self) -> &[ItemId] {
        &self.children
    }

    pub fn x(&self) -> f32 {
        self.x
    }

    pub fn y(&self) -> f32 {
        self.y
    }

    pub fn width(&self) -> f32 {
        self.width
    }

    pub fn height(&self) -> f32 {
        self.height
    }

    pub fn implicit_width(&self) -> f32 {
        self.implicit_width
    }

    pub fn implicit_height(&self) -> f32 {
        self.implicit_height
    }

    pub fn width_explicit(&self) -> bool {
        self.width_explicit
    }

    pub fn height_explicit(&self) -> bool {
        self.height_explicit
    }

    pub fn min_width(&self) -> f32 {
        self.min_width
    }

    pub fn max_width(&self) -> f32 {
        self.max_width
    }

    pub fn min_height(&self) -> f32 {
        self.min_height
    }

    pub fn max_height(&self) -> f32 {
        self.max_height
    }

    pub fn geometry(&self) -> Rect {
        Rect::new(self.x, self.y, self.width, self.height)
    }

    pub fn local_rect(&self) -> Rect {
        Rect::new(0.0, 0.0, self.width, self.height)
    }

    pub fn dirty_flags(&self) -> DirtyFlags {
        self.dirty
    }

    pub fn properties(&self) -> &BTreeMap<String, QuickValue> {
        &self.props
    }

    pub fn get_property(&self, name: &str) -> Option<QuickValue> {
        match name {
            "x" => Some(QuickValue::Number(self.x as f64)),
            "y" => Some(QuickValue::Number(self.y as f64)),
            "width" => Some(QuickValue::Number(self.width as f64)),
            "height" => Some(QuickValue::Number(self.height as f64)),
            "implicitWidth" => Some(QuickValue::Number(self.implicit_width as f64)),
            "implicitHeight" => Some(QuickValue::Number(self.implicit_height as f64)),
            "minWidth" | "minimumWidth" => Some(QuickValue::Number(self.min_width as f64)),
            "maxWidth" | "maximumWidth" => Some(QuickValue::Number(self.max_width as f64)),
            "minHeight" | "minimumHeight" => Some(QuickValue::Number(self.min_height as f64)),
            "maxHeight" | "maximumHeight" => Some(QuickValue::Number(self.max_height as f64)),
            "visible" => Some(QuickValue::Bool(self.visible)),
            "enabled" => Some(QuickValue::Bool(self.enabled)),
            "clip" => Some(QuickValue::Bool(self.clip)),
            "opacity" => Some(QuickValue::Number(self.opacity as f64)),
            "z" => Some(QuickValue::Number(self.z as f64)),
            "rotation" => Some(QuickValue::Number(self.rotation as f64)),
            "scale" => Some(QuickValue::Number(self.scale as f64)),
            "baseline" => Some(QuickValue::Number(self.baseline as f64)),
            "type" | "typeName" => Some(QuickValue::String(self.type_name.clone())),
            "parent" => Some(match self.parent {
                Some(p) => QuickValue::Item(p),
                None => QuickValue::Null,
            }),
            "children" => Some(QuickValue::Array(
                self.children.iter().map(|&c| QuickValue::Item(c)).collect(),
            )),
            "data" => {
                let mut data: Vec<QuickValue> =
                    self.children.iter().map(|&c| QuickValue::Item(c)).collect();
                data.extend(self.data_resources.iter().cloned());
                Some(QuickValue::Array(data))
            }
            _ => self.props.get(name).cloned(),
        }
    }
}

/// Arena that owns all items and tracks dirty state.
#[derive(Debug, Default)]
pub struct ItemArena {
    items: Vec<Option<Item>>,
    free: Vec<u32>,
    dirty_queue: Vec<ItemId>,
    revision: u64,
}

impl ItemArena {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn len(&self) -> usize {
        self.items.iter().filter(|slot| slot.is_some()).count()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn contains(&self, id: ItemId) -> bool {
        self.items
            .get(id.index())
            .is_some_and(|slot| slot.is_some())
    }

    pub fn revision(&self) -> u64 {
        self.revision
    }

    fn bump(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    fn get_internal_mut(&mut self, id: ItemId) -> Option<&mut Item> {
        self.items.get_mut(id.index()).and_then(|slot| slot.as_mut())
    }

    pub fn get(&self, id: ItemId) -> Option<&Item> {
        self.items.get(id.index()).and_then(|slot| slot.as_ref())
    }

    /// Mutable item access; marks the item with [`DirtyFlags::ALL`] when the
    /// item exists.
    pub fn item_mut(&mut self, id: ItemId) -> Option<&mut Item> {
        self.mark_dirty(id, DirtyFlags::ALL);
        self.get_internal_mut(id)
    }

    /// All live item ids in arena slot order.
    pub fn ids(&self) -> Vec<ItemId> {
        self.items
            .iter()
            .enumerate()
            .filter_map(|(idx, slot)| slot.as_ref().map(|_| ItemId(idx as u32)))
            .collect()
    }

    /// Iterate over `(ItemId, &Item)` pairs in slot order.
    pub fn iter(&self) -> impl Iterator<Item = (ItemId, &Item)> {
        self.items
            .iter()
            .enumerate()
            .filter_map(|(idx, slot)| slot.as_ref().map(|item| (ItemId(idx as u32), item)))
    }

    pub fn parent(&self, id: ItemId) -> Option<ItemId> {
        self.get(id).and_then(|i| i.parent)
    }

    pub fn children(&self, id: ItemId) -> Option<&[ItemId]> {
        self.get(id).map(|i| i.children.as_slice())
    }

    /// Create an item, optionally attaching it to `parent`.
    pub fn create(&mut self, parent: Option<ItemId>, type_name: impl Into<String>) -> ItemId {
        let parent = parent.filter(|&p| self.contains(p));
        let id = if let Some(idx) = self.free.pop() {
            ItemId(idx)
        } else {
            let idx = self.items.len() as u32;
            self.items.push(None);
            ItemId(idx)
        };
        let mut item = Item::new(id, type_name.into());
        if let Some(p) = parent {
            item.parent = Some(p);
        }
        self.items[id.index()] = Some(item);
        if let Some(p) = parent {
            if let Some(parent_item) = self.get_internal_mut(p) {
                parent_item.children.push(id);
            }
            self.mark_dirty(p, DirtyFlags::CHILDREN | DirtyFlags::GEOMETRY);
        }
        self.mark_dirty(id, DirtyFlags::ALL);
        self.bump();
        id
    }

    /// Remove an item and all of its descendants. Returns true when found.
    pub fn remove(&mut self, id: ItemId) -> bool {
        if !self.contains(id) {
            return false;
        }
        let parent = self.parent(id);
        let mut stack = vec![id];
        let mut removed = Vec::new();
        while let Some(current) = stack.pop() {
            if let Some(item) = self.get(current) {
                if item.parent != parent || current == id || item.parent.is_some() {
                    // Push children; only reachable live items.
                }
                for &child in &item.children {
                    stack.push(child);
                }
            }
            removed.push(current);
        }
        let removed_set: std::collections::BTreeSet<ItemId> = removed.iter().copied().collect();
        if let Some(p) = parent {
            if let Some(parent_item) = self.get_internal_mut(p) {
                parent_item.children.retain(|&c| c != id);
            }
        }
        for rid in &removed {
            if let Some(slot) = self.items.get_mut(rid.index()) {
                *slot = None;
            }
            self.free.push(rid.0);
        }
        self.dirty_queue.retain(|d| !removed_set.contains(d));
        if let Some(p) = parent {
            self.mark_dirty(p, DirtyFlags::CHILDREN | DirtyFlags::GEOMETRY);
        }
        self.bump();
        true
    }

    /// Detach `id` and attach it under `parent`.
    pub fn set_parent(&mut self, id: ItemId, parent: Option<ItemId>) -> Result<(), ItemError> {
        if !self.contains(id) {
            return Err(ItemError::NotFound);
        }
        if let Some(new_parent) = parent {
            if !self.contains(new_parent) {
                return Err(ItemError::NotFound);
            }
            if new_parent == id || self.is_ancestor(id, new_parent) {
                return Err(ItemError::Cycle);
            }
        }
        let old_parent = self.parent(id);
        if old_parent == parent {
            return Ok(());
        }
        if let Some(old) = old_parent {
            if let Some(old_item) = self.get_internal_mut(old) {
                old_item.children.retain(|&c| c != id);
            }
        }
        if let Some(new_parent) = parent {
            if let Some(new_item) = self.get_internal_mut(new_parent) {
                new_item.children.push(id);
            }
        }
        if let Some(item) = self.get_internal_mut(id) {
            item.parent = parent;
        }
        if let Some(old) = old_parent {
            self.mark_dirty(old, DirtyFlags::CHILDREN | DirtyFlags::GEOMETRY);
        }
        if let Some(new_parent) = parent {
            self.mark_dirty(new_parent, DirtyFlags::CHILDREN | DirtyFlags::GEOMETRY);
        }
        self.mark_dirty(id, DirtyFlags::ALL);
        self.bump();
        Ok(())
    }

    pub fn add_child(&mut self, parent: ItemId, child: ItemId) -> Result<(), ItemError> {
        self.set_parent(child, Some(parent))
    }

    fn is_ancestor(&self, ancestor: ItemId, mut node: ItemId) -> bool {
        let mut guard = 0;
        while let Some(parent) = self.parent(node) {
            if parent == ancestor {
                return true;
            }
            node = parent;
            guard += 1;
            if guard > 1_000_000 {
                break;
            }
        }
        false
    }

    // ------------------------------------------------------------------
    // Default `data` property and dynamic properties
    // ------------------------------------------------------------------

    pub fn data(&self, id: ItemId) -> Option<QuickValue> {
        self.get(id)?.get_property("data")
    }

    /// Append a value to the default `data` property. Item values become
    /// children; other values are stored as resources.
    pub fn add_data(&mut self, id: ItemId, value: QuickValue) {
        if !self.contains(id) {
            return;
        }
        match value {
            QuickValue::Item(child) => {
                if self.contains(child) && child != id && !self.is_ancestor(child, id) {
                    let _ = self.set_parent(child, Some(id));
                }
            }
            other => {
                if let Some(item) = self.get_internal_mut(id) {
                    item.data_resources.push(other);
                }
            }
        }
        self.mark_dirty(id, DirtyFlags::CHILDREN | DirtyFlags::PROPERTY);
        self.bump();
    }

    pub fn set_property(&mut self, id: ItemId, name: &str, value: QuickValue) {
        if !self.contains(id) {
            return;
        }
        match name {
            "x" => {
                if let Some(v) = value.as_f32() {
                    self.set_x(id, v);
                }
            }
            "y" => {
                if let Some(v) = value.as_f32() {
                    self.set_y(id, v);
                }
            }
            "width" => {
                if let Some(v) = value.as_f32() {
                    self.set_width(id, v);
                }
            }
            "height" => {
                if let Some(v) = value.as_f32() {
                    self.set_height(id, v);
                }
            }
            "implicitWidth" | "implicit_width" => {
                if let Some(v) = value.as_f32() {
                    self.set_implicit_width(id, v);
                }
            }
            "implicitHeight" | "implicit_height" => {
                if let Some(v) = value.as_f32() {
                    self.set_implicit_height(id, v);
                }
            }
            "minWidth" | "minimumWidth" => {
                if let Some(v) = value.as_f32() {
                    self.set_min_width(id, v);
                }
            }
            "maxWidth" | "maximumWidth" => {
                if let Some(v) = value.as_f32() {
                    self.set_max_width(id, v);
                }
            }
            "minHeight" | "minimumHeight" => {
                if let Some(v) = value.as_f32() {
                    self.set_min_height(id, v);
                }
            }
            "maxHeight" | "maximumHeight" => {
                if let Some(v) = value.as_f32() {
                    self.set_max_height(id, v);
                }
            }
            "visible" => {
                if let Some(v) = value.as_bool() {
                    self.set_visible(id, v);
                }
            }
            "enabled" => {
                if let Some(v) = value.as_bool() {
                    self.set_enabled(id, v);
                }
            }
            "clip" => {
                if let Some(v) = value.as_bool() {
                    self.set_clip(id, v);
                }
            }
            "opacity" => {
                if let Some(v) = value.as_f32() {
                    self.set_opacity(id, v);
                }
            }
            "z" => {
                if let Some(v) = value.as_f32() {
                    self.set_z(id, v);
                }
            }
            "rotation" => {
                if let Some(v) = value.as_f32() {
                    self.set_rotation(id, v);
                }
            }
            "scale" => {
                if let Some(v) = value.as_f32() {
                    self.set_scale(id, v);
                }
            }
            "baseline" => {
                if let Some(v) = value.as_f32() {
                    self.set_baseline(id, v);
                }
            }
            "transformOrigin" => {
                if let Some(origin) = value.as_str().and_then(TransformOrigin::parse) {
                    self.set_transform_origin(id, origin);
                }
            }
            "color" => {
                // Accept string colors and normalize to Color values.
                let value = match &value {
                    QuickValue::String(s) => Color::parse(s)
                        .map(QuickValue::Color)
                        .unwrap_or(value.clone()),
                    other => other.clone(),
                };
                self.set_dynamic_property(id, name, value);
            }
            _ => self.set_dynamic_property(id, name, value),
        }
    }

    fn set_dynamic_property(&mut self, id: ItemId, name: &str, value: QuickValue) {
        if let Some(item) = self.get_internal_mut(id) {
            if value.is_null() {
                item.props.remove(name);
            } else {
                item.props.insert(name.to_string(), value);
            }
        }
        self.mark_dirty(id, DirtyFlags::PROPERTY);
        self.bump();
    }

    pub fn property(&self, id: ItemId, name: &str) -> Option<QuickValue> {
        self.get(id)?.get_property(name)
    }

    // ------------------------------------------------------------------
    // Geometry and visual setters
    // ------------------------------------------------------------------

    pub fn set_x(&mut self, id: ItemId, value: f32) -> bool {
        self.update_geometry(id, Some(value), None, None, None)
    }

    pub fn set_y(&mut self, id: ItemId, value: f32) -> bool {
        self.update_geometry(id, None, Some(value), None, None)
    }

    pub fn set_position(&mut self, id: ItemId, x: f32, y: f32) -> bool {
        self.update_geometry(id, Some(x), Some(y), None, None)
    }

    pub fn set_width(&mut self, id: ItemId, value: f32) -> bool {
        let value = value.max(0.0);
        if let Some(item) = self.get_internal_mut(id) {
            item.width_explicit = true;
        }
        self.update_geometry(id, None, None, Some(value), None)
    }

    pub fn set_height(&mut self, id: ItemId, value: f32) -> bool {
        let value = value.max(0.0);
        if let Some(item) = self.get_internal_mut(id) {
            item.height_explicit = true;
        }
        self.update_geometry(id, None, None, None, Some(value))
    }

    pub fn set_size(&mut self, id: ItemId, width: f32, height: f32) -> bool {
        self.set_width(id, width) | self.set_height(id, height)
    }

    /// Set implicit width/height and, when the item has no explicit width,
    /// mirror the implicit size into `width`/`height` (QtQuick behavior).
    pub fn set_implicit_width(&mut self, id: ItemId, value: f32) -> bool {
        let value = value.max(0.0);
        let mut changed = false;
        let mut mark_prop = false;
        if let Some(item) = self.get_internal_mut(id) {
            if !approx_eq(item.implicit_width, value) {
                item.implicit_width = value;
                mark_prop = true;
                changed = true;
            }
            let anchored = item.anchors.controls_width();
            if !item.width_explicit && !anchored && !approx_eq(item.width, value) {
                item.width = value;
                changed = true;
            }
        }
        if mark_prop {
            self.mark_dirty(id, DirtyFlags::PROPERTY);
        }
        if changed {
            self.mark_dirty(id, DirtyFlags::GEOMETRY | DirtyFlags::TRANSFORM);
            self.bump();
        }
        changed
    }

    pub fn set_implicit_height(&mut self, id: ItemId, value: f32) -> bool {
        let value = value.max(0.0);
        let mut changed = false;
        let mut mark_prop = false;
        if let Some(item) = self.get_internal_mut(id) {
            if !approx_eq(item.implicit_height, value) {
                item.implicit_height = value;
                mark_prop = true;
                changed = true;
            }
            let anchored = item.anchors.controls_height();
            if !item.height_explicit && !anchored && !approx_eq(item.height, value) {
                item.height = value;
                changed = true;
            }
        }
        if mark_prop {
            self.mark_dirty(id, DirtyFlags::PROPERTY);
        }
        if changed {
            self.mark_dirty(id, DirtyFlags::GEOMETRY | DirtyFlags::TRANSFORM);
            self.bump();
        }
        changed
    }

    pub fn set_implicit_size(&mut self, id: ItemId, width: f32, height: f32) -> bool {
        let a = self.set_implicit_width(id, width);
        let b = self.set_implicit_height(id, height);
        a | b
    }

    pub fn set_min_width(&mut self, id: ItemId, value: f32) -> bool {
        self.set_scalar_prop(id, |i| &mut i.min_width, value.max(0.0))
    }

    pub fn set_max_width(&mut self, id: ItemId, value: f32) -> bool {
        self.set_scalar_prop(id, |i| &mut i.max_width, value.max(0.0))
    }

    pub fn set_min_height(&mut self, id: ItemId, value: f32) -> bool {
        self.set_scalar_prop(id, |i| &mut i.min_height, value.max(0.0))
    }

    pub fn set_max_height(&mut self, id: ItemId, value: f32) -> bool {
        self.set_scalar_prop(id, |i| &mut i.max_height, value.max(0.0))
    }

    pub fn set_visible(&mut self, id: ItemId, value: bool) -> bool {
        self.set_bool_prop(id, |i| &mut i.visible, value)
    }

    pub fn set_enabled(&mut self, id: ItemId, value: bool) -> bool {
        self.set_bool_prop(id, |i| &mut i.enabled, value)
    }

    pub fn set_clip(&mut self, id: ItemId, value: bool) -> bool {
        self.set_bool_prop(id, |i| &mut i.clip, value)
    }

    pub fn set_opacity(&mut self, id: ItemId, value: f32) -> bool {
        self.set_scalar_prop(id, |i| &mut i.opacity, value.clamp(0.0, 1.0))
    }

    pub fn set_z(&mut self, id: ItemId, value: f32) -> bool {
        self.set_scalar_prop(id, |i| &mut i.z, value)
    }

    pub fn set_rotation(&mut self, id: ItemId, value: f32) -> bool {
        let changed = self.set_scalar_prop(id, |i| &mut i.rotation, value);
        if changed {
            self.mark_dirty(id, DirtyFlags::TRANSFORM);
        }
        changed
    }

    pub fn set_scale(&mut self, id: ItemId, value: f32) -> bool {
        let changed = self.set_scalar_prop(id, |i| &mut i.scale, value);
        if changed {
            self.mark_dirty(id, DirtyFlags::TRANSFORM);
        }
        changed
    }

    pub fn set_baseline(&mut self, id: ItemId, value: f32) -> bool {
        self.set_scalar_prop(id, |i| &mut i.baseline, value)
    }

    pub fn set_transform_origin(&mut self, id: ItemId, origin: TransformOrigin) -> bool {
        let mut changed = false;
        if let Some(item) = self.get_internal_mut(id) {
            if item.transform_origin != origin {
                item.transform_origin = origin;
                changed = true;
            }
        }
        if changed {
            self.mark_dirty(id, DirtyFlags::TRANSFORM | DirtyFlags::PROPERTY);
            self.bump();
        }
        changed
    }

    pub fn set_transforms(&mut self, id: ItemId, transforms: Vec<Transform>) -> bool {
        let mut changed = false;
        if let Some(item) = self.get_internal_mut(id) {
            if item.transforms != transforms {
                item.transforms = transforms;
                changed = true;
            }
        }
        if changed {
            self.mark_dirty(id, DirtyFlags::TRANSFORM);
            self.bump();
        }
        changed
    }

    pub fn push_transform(&mut self, id: ItemId, transform: Transform) -> bool {
        if let Some(item) = self.get_internal_mut(id) {
            item.transforms.push(transform);
            self.mark_dirty(id, DirtyFlags::TRANSFORM);
            self.bump();
            true
        } else {
            false
        }
    }

    pub fn clear_transforms(&mut self, id: ItemId) -> bool {
        let mut changed = false;
        if let Some(item) = self.get_internal_mut(id) {
            if !item.transforms.is_empty() {
                item.transforms.clear();
                changed = true;
            }
        }
        if changed {
            self.mark_dirty(id, DirtyFlags::TRANSFORM);
            self.bump();
        }
        changed
    }

    pub fn set_input_mask(&mut self, id: ItemId, mask: InputMask) -> bool {
        let mut changed = false;
        if let Some(item) = self.get_internal_mut(id) {
            if item.input_mask != mask {
                item.input_mask = mask;
                changed = true;
            }
        }
        if changed {
            self.mark_dirty(id, DirtyFlags::PROPERTY);
            self.bump();
        }
        changed
    }

    fn set_scalar_prop(
        &mut self,
        id: ItemId,
        field: impl FnOnce(&mut Item) -> &mut f32,
        value: f32,
    ) -> bool {
        let mut changed = false;
        if let Some(item) = self.get_internal_mut(id) {
            let slot = field(item);
            if !approx_eq(*slot, value) {
                *slot = value;
                changed = true;
            }
        }
        if changed {
            self.mark_dirty(id, DirtyFlags::PROPERTY | DirtyFlags::GEOMETRY | DirtyFlags::TRANSFORM);
            self.bump();
        }
        changed
    }

    fn set_bool_prop(
        &mut self,
        id: ItemId,
        field: impl FnOnce(&mut Item) -> &mut bool,
        value: bool,
    ) -> bool {
        let mut changed = false;
        if let Some(item) = self.get_internal_mut(id) {
            let slot = field(item);
            if *slot != value {
                *slot = value;
                changed = true;
            }
        }
        if changed {
            self.mark_dirty(id, DirtyFlags::PROPERTY | DirtyFlags::GEOMETRY);
            self.bump();
        }
        changed
    }

    /// Update geometry without changing the explicit-width/height flags. Used
    /// by anchors, layouts and the QML bridge for computed geometry.
    pub fn update_geometry(
        &mut self,
        id: ItemId,
        x: Option<f32>,
        y: Option<f32>,
        width: Option<f32>,
        height: Option<f32>,
    ) -> bool {
        let mut changed = false;
        let mut geom_changed = false;
        if let Some(item) = self.get_internal_mut(id) {
            if let Some(v) = x {
                if !approx_eq(item.x, v) {
                    item.x = v;
                    changed = true;
                    geom_changed = true;
                }
            }
            if let Some(v) = y {
                if !approx_eq(item.y, v) {
                    item.y = v;
                    changed = true;
                    geom_changed = true;
                }
            }
            if let Some(v) = width {
                let v = v.max(0.0);
                if !approx_eq(item.width, v) {
                    item.width = v;
                    changed = true;
                    geom_changed = true;
                }
            }
            if let Some(v) = height {
                let v = v.max(0.0);
                if !approx_eq(item.height, v) {
                    item.height = v;
                    changed = true;
                    geom_changed = true;
                }
            }
        }
        if changed {
            let mut flags = DirtyFlags::GEOMETRY | DirtyFlags::TRANSFORM;
            if !geom_changed {
                flags = DirtyFlags::PROPERTY;
            }
            self.mark_dirty(id, flags);
            self.bump();
        }
        changed
    }

    /// Internal alias used by anchor/layout resolvers.
    pub(crate) fn set_geometry_computed(
        &mut self,
        id: ItemId,
        x: Option<f32>,
        y: Option<f32>,
        width: Option<f32>,
        height: Option<f32>,
    ) -> bool {
        self.update_geometry(id, x, y, width, height)
    }

    // ------------------------------------------------------------------
    // Visibility, enablement and transforms
    // ------------------------------------------------------------------

    /// Effective visibility (all ancestors must be visible).
    pub fn effective_visible(&self, id: ItemId) -> bool {
        let mut current = Some(id);
        let mut guard = 0;
        while let Some(cid) = current {
            let Some(item) = self.get(cid) else {
                return false;
            };
            if !item.visible {
                return false;
            }
            current = item.parent;
            guard += 1;
            if guard > 1_000_000 {
                break;
            }
        }
        true
    }

    /// Effective enablement (all ancestors must be enabled).
    pub fn effective_enabled(&self, id: ItemId) -> bool {
        let mut current = Some(id);
        let mut guard = 0;
        while let Some(cid) = current {
            let Some(item) = self.get(cid) else {
                return false;
            };
            if !item.enabled {
                return false;
            }
            current = item.parent;
            guard += 1;
            if guard > 1_000_000 {
                break;
            }
        }
        true
    }

    /// Local-to-parent transform of an item: translation, rotation/scale
    /// around `transformOrigin`, then each entry of `transforms` in order.
    pub fn local_transform(&self, id: ItemId) -> Affine2D {
        let Some(item) = self.get(id) else {
            return Affine2D::IDENTITY;
        };
        if !item.scale.is_finite()
            || !item.rotation.is_finite()
            || !item.x.is_finite()
            || !item.y.is_finite()
        {
            return Affine2D::IDENTITY;
        }
        let origin = item.transform_origin.point_for(item.width, item.height);
        let mut m = Affine2D::rotate_about(item.rotation, origin.x, origin.y)
            .mul(Affine2D::scale_about(item.scale, item.scale, origin.x, origin.y));
        for t in &item.transforms {
            m = t.to_affine().mul(m);
        }
        Affine2D::translate(item.x, item.y).mul(m)
    }

    /// Parent-to-world transform (identity for roots).
    pub fn parent_world_transform(&self, id: ItemId) -> Affine2D {
        let Some(parent) = self.parent(id) else {
            return Affine2D::IDENTITY;
        };
        self.world_transform(parent)
    }

    /// Local-to-world transform composed down the parent chain.
    pub fn world_transform(&self, id: ItemId) -> Affine2D {
        let mut chain = Vec::new();
        let mut current = Some(id);
        let mut guard = 0;
        while let Some(cid) = current {
            if !self.contains(cid) {
                return Affine2D::IDENTITY;
            }
            chain.push(cid);
            current = self.parent(cid);
            guard += 1;
            if guard > 1_000_000 {
                break;
            }
        }
        let mut world = Affine2D::IDENTITY;
        for &node in chain.iter().rev() {
            world = world.mul(self.local_transform(node));
        }
        world
    }

    pub fn map_to_world(&self, id: ItemId, point: Point) -> Option<Point> {
        if !self.contains(id) {
            return None;
        }
        Some(self.world_transform(id).map_point(point))
    }

    pub fn map_from_world(&self, id: ItemId, point: Point) -> Option<Point> {
        if !self.contains(id) {
            return None;
        }
        self.world_transform(id).map_point_inverse(point)
    }

    pub fn map_rect_to_world(&self, id: ItemId, rect: Rect) -> Option<Rect> {
        if !self.contains(id) {
            return None;
        }
        Some(self.world_transform(id).map_rect_bounds(rect))
    }

    // ------------------------------------------------------------------
    // Dirty scheduling
    // ------------------------------------------------------------------

    pub fn mark_dirty(&mut self, id: ItemId, flags: DirtyFlags) {
        if flags.is_empty() {
            return;
        }
        let mut enqueue = false;
        if let Some(item) = self.get_internal_mut(id) {
            let was_empty = item.dirty.is_empty();
            item.dirty.insert(flags);
            if was_empty {
                enqueue = true;
            }
        }
        if enqueue {
            self.dirty_queue.push(id);
            self.bump();
        }
    }

    pub fn dirty_flags(&self, id: ItemId) -> DirtyFlags {
        self.get(id).map(|i| i.dirty).unwrap_or(DirtyFlags::NONE)
    }

    pub fn is_dirty(&self, id: ItemId) -> bool {
        self.get(id).is_some_and(|i| !i.dirty.is_empty())
    }

    pub fn dirty_items(&self) -> &[ItemId] {
        &self.dirty_queue
    }

    pub fn dirty_count(&self) -> usize {
        self.dirty_queue.len()
    }

    /// Clear dirty flags and return the items that were pending.
    pub fn take_dirty(&mut self) -> Vec<ItemId> {
        let queue = std::mem::take(&mut self.dirty_queue);
        for &id in &queue {
            if let Some(item) = self.get_internal_mut(id) {
                item.dirty = DirtyFlags::NONE;
            }
        }
        queue
    }

    pub fn clear_dirty(&mut self) {
        let queue = std::mem::take(&mut self.dirty_queue);
        for id in queue {
            if let Some(item) = self.get_internal_mut(id) {
                item.dirty = DirtyFlags::NONE;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arena_creates_persistent_ids_and_removes_subtrees() {
        let mut arena = ItemArena::new();
        let root = arena.create(None, "Item");
        let child = arena.create(Some(root), "Rectangle");
        let grand = arena.create(Some(child), "Text");
        let other = arena.create(Some(root), "Item");
        assert_eq!(arena.len(), 4);
        assert_eq!(arena.parent(grand), Some(child));
        assert_eq!(arena.children(root).unwrap().len(), 2);
        assert!(arena.remove(child));
        assert!(!arena.contains(child));
        assert!(!arena.contains(grand));
        assert!(arena.contains(root));
        assert!(arena.contains(other));
        // Slot reuse keeps ids valid and unique.
        let reused = arena.create(Some(root), "Item");
        assert_eq!(arena.len(), 3);
        assert_ne!(reused, child);
        assert!(arena.contains(reused));
    }

    #[test]
    fn data_property_includes_children_and_resources() {
        let mut arena = ItemArena::new();
        let root = arena.create(None, "Item");
        let child = arena.create(None, "Rectangle");
        arena.add_data(root, QuickValue::Item(child));
        arena.add_data(root, QuickValue::String("resource".into()));
        let data = arena.data(root).unwrap();
        let arr = data.as_array().unwrap();
        assert_eq!(arr.len(), 2);
        assert_eq!(arr[0], QuickValue::Item(child));
        assert_eq!(arr[1], QuickValue::String("resource".into()));
        assert_eq!(arena.parent(child), Some(root));
        // Adding an ancestor as a child is ignored (no cycles).
        arena.add_data(child, QuickValue::Item(root));
        assert_eq!(arena.parent(root), None);
    }

    #[test]
    fn dynamic_properties_and_core_mapping() {
        let mut arena = ItemArena::new();
        let root = arena.create(None, "Rectangle");
        arena.set_property(root, "width", QuickValue::Number(120.0));
        arena.set_property(root, "color", QuickValue::String("#ff0000".into()));
        arena.set_property(root, "radius", QuickValue::Number(8.0));
        assert_eq!(arena.property(root, "width"), Some(QuickValue::Number(120.0)));
        assert_eq!(
            arena.property(root, "color"),
            Some(QuickValue::Color(Color::from_rgb8(255, 0, 0)))
        );
        assert_eq!(arena.property(root, "radius"), Some(QuickValue::Number(8.0)));
        assert_eq!(arena.property(root, "missing"), None);
    }

    #[test]
    fn transforms_scale_and_rotate_around_origin() {
        let mut arena = ItemArena::new();
        let root = arena.create(None, "Item");
        arena.set_size(root, 100.0, 50.0);
        arena.set_x(root, 10.0);
        arena.set_y(root, 20.0);
        arena.set_scale(root, 2.0);
        // Default origin is Center.
        let p = arena.map_to_world(root, Point::new(50.0, 25.0)).unwrap();
        assert!((p.x - 60.0).abs() < 1e-4);
        assert!((p.y - 45.0).abs() < 1e-4);
        arena.set_transform_origin(root, TransformOrigin::TopLeft);
        let p = arena.map_to_world(root, Point::new(50.0, 25.0)).unwrap();
        assert!((p.x - 110.0).abs() < 1e-4);
        assert!((p.y - 70.0).abs() < 1e-4);
        arena.set_scale(root, 1.0);
        arena.set_rotation(root, 90.0);
        // Rotation is clockwise in screen coordinates around top-left.
        let p = arena.map_to_world(root, Point::new(10.0, 0.0)).unwrap();
        assert!((p.x - 10.0).abs() < 1e-3);
        assert!((p.y - 30.0).abs() < 1e-3);
        let back = arena.map_from_world(root, p).unwrap();
        assert!((back.x - 10.0).abs() < 1e-3);
        assert!((back.y - 0.0).abs() < 1e-3);
    }

    #[test]
    fn dirty_scheduling_deduplicates_until_cleared() {
        let mut arena = ItemArena::new();
        let root = arena.create(None, "Item");
        let _ = arena.take_dirty();
        arena.set_width(root, 10.0);
        arena.set_height(root, 20.0);
        arena.set_visible(root, false);
        assert_eq!(arena.dirty_items(), &[root]);
        assert!(arena.dirty_flags(root).contains(DirtyFlags::GEOMETRY));
        assert!(arena.dirty_flags(root).contains(DirtyFlags::PROPERTY));
        let taken = arena.take_dirty();
        assert_eq!(taken, vec![root]);
        assert_eq!(arena.dirty_count(), 0);
        assert!(!arena.is_dirty(root));
    }

    #[test]
    fn implicit_size_mirrors_into_width_until_explicit() {
        let mut arena = ItemArena::new();
        let root = arena.create(None, "Text");
        arena.set_implicit_size(root, 80.0, 20.0);
        assert_eq!(arena.get(root).unwrap().width(), 80.0);
        assert_eq!(arena.get(root).unwrap().height(), 20.0);
        arena.set_width(root, 150.0);
        arena.set_implicit_width(root, 90.0);
        let item = arena.get(root).unwrap();
        assert_eq!(item.width(), 150.0);
        assert_eq!(item.implicit_width(), 90.0);
    }
}
