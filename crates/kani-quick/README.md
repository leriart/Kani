# kani-quick

Pure-Rust QtQuick core for the Kani engine: item tree, anchors, layouts, text
metrics hook, headless input routing, animations/behaviors, states and simple
Flickable/ListView calculators. It has **no Qt, cxx, QRhi, QML runtime, wgpu or
Wayland dependency** and no external crate dependencies.

`kani-quick` is the middle layer between the QML runtime (`qml-runtime`) and
the renderer (`kani-render`):

```text
QML source / bindings (qml-runtime)
        │  creates objects, sets properties, calls methods
        ▼
kani-quick (this crate)
  ItemArena + anchors + layouts + text layout + input + animations/states
        │  resolved geometry, world transforms, paint order, text line boxes
        ▼
renderer (kani-render) / platform input (kani-wayland)
```

## Modules

| Module | Responsibility |
| --- | --- |
| `item` | Stable `ItemId` arena (`ItemArena`, `Item`), parent/children/default `data`, dynamic property map (`QuickValue`), geometry/visual flags, implicit sizes, min/max, transform origin/rotation/scale/transform list, affine world mapping, dirty scheduling |
| `geometry` | `Point`, `Size`, `Rect`, `Affine2D` (translation, scale, rotation, composition, inverse, rect bounds) |
| `value` | `QuickValue` (null/bool/number/string/color/array/object/item ref) and `Color` parsing/interpolation |
| `anchors` | `Anchors` (left/right/top/bottom, horizontal/vertical center, baseline, fill, centerIn, margins, per-edge margins, offsets), `resolve_anchors` with bounded passes and `AnchorProblem` diagnostics |
| `layout` | Positioners `Row`/`Column`/`Grid`/`Flow` and QtQuick.Layouts `RowLayout`/`ColumnLayout`/`GridLayout` with `Layout.*` attached properties (`LayoutAttached`), `LayoutParams` for container spacing/padding/columns/rows/flow |
| `text` | `TextMeasurer` hook (`font_metrics` + `measure_run`), `CallbackMeasurer`, deterministic `ApproximateTextMeasurer`; `layout_text`/`TextLayout` with wrap, elide, alignment, line boxes |
| `input` | Transformed hit-testing (visible/enabled/clip/z/input masks), pointer/tap/drag/point/wheel handlers, hover, focus chain, key events, `ShortcutRegistry` |
| `animation` | Qt easing set (`Easing`), `Number`/`Color`/`Property` animations, sequential/parallel/pause groups, loops, pause/resume, `Behavior on`, deterministic `AnimationEngine::tick(dt_ms)` |
| `states` | `State`, `PropertyChanges`/`AnchorChanges`, `Transition` matching and immediate/animated state application |
| `views` | `FlickableState` clamping/flick helpers and `ListViewLayout` virtualized linear layout/scroll modes |

Headless tests only need `cargo test -p kani-quick`; nothing touches a display,
audio device, compositor or user session.

## QML runtime mapping

### Creating items and properties

The QML runtime creates one `ItemArena` per window/scene and maps each QML
`Item` (and subclass) to an `ItemId`:

| QML declaration | `kani-quick` call |
| --- | --- |
| `Item { ... }` / `Rectangle { ... }` / `Text { ... }` | `arena.create(parent, "Item"/"Rectangle"/"Text")` |
| children / default `data` list | children are created with `Some(parent)` or attached with `arena.add_data(parent, QuickValue::Item(child))`; non-item resources go through `QuickValue` values in `add_data` |
| `x`, `y`, `width`, `height`, `implicitWidth`, `implicitHeight`, `visible`, `enabled`, `clip`, `opacity`, `z`, `rotation`, `scale`, `minWidth`/`maxWidth`/`minHeight`/`maxHeight`, `baseline`, `transformOrigin` | `arena.set_property(id, name, QuickValue)` or the typed setters (`set_x`, `set_size`, `set_implicit_size`, ...) |
| any dynamic/declared property (`color`, `radius`, `font.pixelSize`, custom `property int`) | `arena.set_property(id, name, QuickValue)`; unknown names live in the item's dynamic property map, and reading uses `arena.property(id, name)` |
| `transform: [Translate{}, Scale{}, Rotation{}]` / `scale`, `rotation`, `transformOrigin` | `arena.push_transform(id, Transform::...)`; `set_scale`/`set_rotation`/`set_transform_origin` |
| `parent` / `children` | `arena.set_parent(id, Some(parent))` / `arena.children(id)`; reparenting rejects cycles with `ItemError::Cycle` |

`set_property` normalizes core properties and string colors (`#rgb`,
`#rrggbb`, `#aarrggbb` in Qt order, named basics) into `QuickValue::Color`.
The `data` property returns the children as `QuickValue::Item` followed by
attached resource values. Setting an unknown property to `QuickValue::Null`
removes it. `width`/`height` set explicitly set the explicit flags; implicit
size changes mirror into `width`/`height` only while the item is not explicitly
sized and its anchors do not stretch that axis (so `Text`/`Image` implicit
sizing works naturally).

### Anchors

`Item::anchors` is the `anchors.*` group:

| QML | `kani-quick` |
| --- | --- |
| `anchors.left: parent.left` | `anchors.set_left(AnchorTarget::Parent)` |
| `anchors.left: sibling.right` | `anchors.set_anchor_to_line(AnchorLine::Left, AnchorTarget::Item(sib), AnchorLine::Right)` (or `AnchorTarget::ItemLine(sib, AnchorLine::Right)`) |
| `anchors.right/top/bottom/horizontalCenter/verticalCenter/baseline` | `set_right`/`set_top`/`set_bottom`/`set_horizontal_center`/`set_vertical_center`/`set_baseline` (same-line default; `set_anchor_to_line` for cross-line targets) |
| `anchors.fill: target` | `anchors.set_fill(target)` (expands to all four edges) |
| `anchors.centerIn: target` | `anchors.set_center_in(target)` (expands to both center lines) |
| `anchors.margins`, `leftMargin`, ... | `anchors.margins: Margins`, per-edge `left_margin: Option<f32>` etc. |
| `anchors.leftOffset`, `horizontalCenterOffset`, ... | corresponding `f32` fields on `Anchors` |

After changing anchors/geometry, call `resolve_tree(&mut arena)` (which runs
layouts and anchors until convergence and clears dirty flags) or
`resolve_anchors` directly. Resolution rules:

- Targets must be `Parent`/`ParentLine`, a sibling, or the parent item itself.
  Self, child, missing or foreign targets are reported as
  `AnchorProblem::InvalidTarget` and ignored.
- `left`+`right` stretches width (same for `top`+`bottom`); otherwise center
  beats a single edge, and vertical precedence is top+bottom > verticalCenter >
  baseline > single edge. Conflicting combinations produce
  `AnchorProblem::Conflict` and resolve deterministically instead of looping.
- Dependency loops (sibling-to-sibling anchors) are detected, reported as
  `AnchorProblem::Cycle`, and the back edge is dropped. Resolution is bounded
  by `MAX_ANCHOR_PASSES` (16) and reports `Unstable` if still changing.
- Children of positioners/layouts ignore anchors because the layout owns their
  geometry (as in QtQuick).

### Layouts and `Layout.*`

Container nodes use type names `Row`, `Column`, `Grid`, `Flow`, `RowLayout`,
`ColumnLayout`, `GridLayout`. Container parameters live in
`item.layout_params` (`spacing`, `row_spacing`, `column_spacing`, `padding`,
`columns`, `rows`, `flow`). Attached `Layout.*` properties live on each child
in `item.layout` (`LayoutAttached`): `fill_width`/`fill_height`,
`preferred_width`/`preferred_height`, `minimum_width`/`minimum_height`,
`maximum_width`/`maximum_height`, `alignment` (`Alignment` flags with
`HAlign`/`VAlign` interpretation), margins (`margins: Padding` plus per-edge
setters), `row`/`column` (`Option<u32>`), `row_span`/`column_span`.

- `Row`/`Column` position children along one axis, keep the child size, and
  compute implicit size (`spacing`, `padding`).
- `Grid` uses `columns` (default 4 when neither columns nor rows is set) or
  `rows` and cell sizes = max child width/height in each column/row.
- `Flow` wraps at the container width (LeftToRight) or height (TopToBottom)
  when that axis is explicitly sized/anchored; it sets both x and y.
- `RowLayout`/`ColumnLayout` allocate preferred sizes, distribute extra space
  among `fillWidth`/`fillHeight` children proportionally to their preferred
  size (respecting maximum), shrink children down to `minimumWidth`/`Height`
  when the container is too small, and align non-filling children in the cross
  axis (`Alignment` defaults to center). Padding/margins/spacing are included
  in implicit sizes.
- `GridLayout` auto-places children in flow order (honouring `columns`/`rows`
  if set), respects explicit `row`/`column` and spans, sizes rows/columns from
  preferred hints (including spanning items), distributes extra space to
  columns/rows containing fill items, and fills spanning cells.
- Invisible children are skipped by both positioners and layouts.

`resolve_layouts` runs bottom-up in bounded passes; `resolve_tree` alternates
layouts and anchors so anchored containers resize their contents.

### Text

`Text` items map font/style properties to `FontStyle`/`TextStyle` and call a
`TextMeasurer`:

- `font_metrics(font)` supplies ascent/descent/line height; `measure_run(text,
  font)` supplies run widths. `ApproximateTextMeasurer` is deterministic for
  tests; a real renderer/font backend implements the trait (or
  `CallbackMeasurer` wraps closures).
- Build `TextLayoutInput { text, style, available_width, available_height }`
  and call `measurer.layout(&input)` (or `layout_text(&measurer, &input)`).
  `TextStyle` carries `wrap` (`NoWrap`/`WordWrap`/`WrapAnywhere`), `elide`
  (`None`/`ElideLeft`/`ElideRight`/`ElideMiddle`), horizontal alignment and
  vertical alignment.
- Set the `Text` item's implicit size from `layout.metrics.width/height`.
- The renderer consumes `TextLayout.lines`: each `TextLine` has already wrapped
  and elided `text`, alignment `x`, line `y`, `width`, `height`, `baseline`,
  and `elided` flag. `metrics.baseline` is the first-line baseline.

### Input

Pass window logical coordinates to `InputSystem`:

- Hit-testing uses `world_transform` + inverse mapping, so parent/child
  rotation, scaling, transform origin and transform lists work; `visible`,
  `enabled` (propagated), `clip` and sibling `z` order are honoured.
  `hit_test` is geometric; `hit_test_input(arena, point, InputKind)` filters by
  handlers and `Item::input_mask`.
- Handlers attach to items: `add_mouse_area`, `add_hover_handler`,
  `add_tap_handler`, `add_drag_handler`, `add_point_handler`,
  `add_wheel_handler`; configuration structs mirror QML properties
  (`MouseAreaConfig`, `TapConfig`, `DragConfig` with `threshold`,
  `axis_lock`, target, `x_enabled`/`y_enabled`, `PointConfig`).
- `pointer_move`, `pointer_press`, `pointer_release`, `pointer_wheel` accept
  window coordinates and return `Vec<InputEvent>` (generic `Pointer*` events
  plus handler signals such as `MouseClicked`, `MouseDoubleClicked`,
  `HoverEnter/Leave`, `Tap/DoubleTap`, `DragStarted/Updated/Finished`,
  `PointPressed/Moved/Released`, `Wheel`). Dragging writes the target item's
  geometry back into the arena (dirtying it), mapped through the target
  parent's world transform.
- `InputMask` on the item gates pointer/hover/wheel acceptance and accepted
  buttons; handler configs further filter buttons. `advance_time`/`set_time`
  drive deterministic double-click/tap timing.
- Focus: `add_focusable(item, tab_index)` builds the tab chain;
  `set_focus`, `focus_next`, `focus_previous` emit `FocusChanged`. `key_press`/
  `key_press_event` deliver `KeyPressed`/`KeyReleased` to the focused item,
  move focus on `Tab`/`Shift+Tab`, and match `ShortcutRegistry` entries
  (parsed from strings like `Ctrl+Shift+Q`), emitting `ShortcutActivated`.
  Map QML `Keys`/`Shortcut` objects onto this focus chain and registry.

### Animations and Behaviors

The frameclock calls `AnimationEngine::tick(&mut sink, dt_ms)` with the elapsed
milliseconds since the previous frame; `ItemArena` implements `PropertySink`
(and `MemorySink` is available for tests). QML mapping:

| QML | `AnimationEngine` |
| --- | --- |
| `NumberAnimation`, `ColorAnimation`, `PropertyAnimation` | `add_number`, `add_color`, `add_property` (`from` optional: captured from the sink at first tick when omitted) |
| easing (`Easing.InOutCubic`, ...), `duration`, `loops` | `set_easing`, `set_duration`, `set_loops`/`set_loop_count` (`-1` infinite) |
| `running`, `paused` | `start`, `stop`, `pause`, `resume`, `set_paused` |
| `SequentialAnimation`, `ParallelAnimation`, `PauseAnimation` | build child animations then `add_sequential`, `add_parallel`, `add_pause` |
| `Behavior on x { NumberAnimation { ... } }` | `add_behavior(item, property, BehaviorConfig)`; on a binding change call `notify_property_change(item, prop, old, new)` or `set_property_with_behavior(&mut sink, ...)`; subsequent ticks apply interpolated values |

`Easing` includes all Qt easing families (`Linear`, In/Out/InOut Quad, Cubic,
Quart, Quint, Sine, Expo, Circ, Elastic, Back, Bounce), `Cosine` (same as
`InOutSine`), and parametric `CubicBezier`. Values apply component-wise for
numbers, colors, arrays and objects; other types switch at completion. Every
tick returns `AnimationTick { applied, finished, behavior_finished }`.
`StateMachine::set_state_animated` integrates states/transitions by creating
property animations on the engine for matching transitions.

### Flickable / ListView helpers

`FlickableState` stores viewport/content sizes and clamped `content_x/y`,
with `flick_by`, `visible_content_rect` and `content_item_origin` (no momentum
or rubber-band physics). `ListViewLayout` computes content extent, item rects,
visible index range (`cache_buffer` supported), `index_at` and
`scroll_to_index` (`Start`/`Center`/`End`/`Visible`) for vertical/horizontal
lists. The runtime maps delegated item positions from these rects.

## Renderer consumption

After the QML runtime updates properties/animations, it calls
`resolve_tree(&mut arena)` (layouts + anchors + clear dirty). The renderer /
scene bridge then traverses the arena:

1. Start at root items (`parent() == None`); sort siblings by ascending `z`
   with a stable sort (equal `z` keeps creation/child order).
2. Skip items with `!visible` (and subtrees with `opacity == 0` if desired);
   multiply inherited `opacity`.
3. Compose `arena.local_transform(id)` down the tree (or use
   `arena.world_transform(id)`); local transform = translation by `(x, y)`,
   scale/rotation around `transformOrigin`, then `transforms` in list order.
4. Clip descendants to the item's local rect when `clip` is true.
5. Read type-specific dynamic properties from `arena.property(id, name)`
   (`color`, `radius`, border, gradient, image source, etc.); `type_name`
   selects the visual primitive.
6. For text, use `TextLayout.lines` (text, x/y boxes, baselines) produced by
   the `TextMeasurer`; no extra shaping/elision is needed for layout.
7. `arena.dirty_items()` / `take_dirty()` expose items changed since the last
   pass for incremental scene updates; `resolve_tree` clears them.

Input can be routed either through `InputSystem` or with the same
`hit_test`/`hit_test_input` contract from the platform layer.

## Public API summary

- Tree: `ItemArena`, `ItemId`, `Item`, `ItemError`, `DirtyFlags`, `Transform`,
  `TransformOrigin`, `Point`, `Size`, `Rect`, `Affine2D`, `QuickValue`,
  `Color`.
- Anchors: `Anchors`, `AnchorTarget`, `AnchorLine`, `Margins`,
  `resolve_anchors`, `AnchorReport`, `AnchorProblem`.
- Layouts: `LayoutParams`, `LayoutAttached`, `Padding`, `Alignment`, `HAlign`,
  `VAlign`, `FlowDirection`, `resolve_layouts`, `LayoutReport`.
- Text: `TextMeasurer`, `ApproximateTextMeasurer`, `CallbackMeasurer`,
  `FontStyle`, `TextStyle`, `TextLayoutInput`, `TextLayout`, `TextLine`,
  `TextMetrics`, `FontMetrics`, `layout_text`, `measure_text`.
- Input: `InputSystem`, `InputEvent`, `InputKind`, `InputMask`,
  `HandlerKind`/configs, `HandlerId`, `PointerButton(s)`, `Modifiers`, `Key`,
  `KeyChord`, `KeyEvent`, `ShortcutRegistry`.
- Animation: `AnimationEngine`, `AnimationId`, `AnimationTick`, `AppliedValue`,
  `Easing`, `LoopMode`, `BehaviorConfig`, `PropertySink`, `MemorySink`.
- Optional: `StateMachine`, `State`, `PropertyChange`, `AnchorChange`,
  `Transition`, `FlickableState`, `ListViewLayout`.
- Entry point: `resolve_tree(&mut ItemArena) -> TreeUpdateReport`.

## Current limitations

- Bindings, JS evaluation, QML object construction and signal wiring belong to
  the QML runtime; this crate only provides the scene/property/layout/animation
  core and `PropertySink` callbacks.
- Text metrics are approximate by default (deterministic proportional model);
  real shaping/kerning/fallback comes from the renderer's `TextMeasurer`.
- Anchor line targeting covers same-line and explicit cross-line targets, but
  complex QML positioning hints (e.g. `LayoutMirroring`, RTL layout direction,
  baseline-only text layout) are not modelled.
- Layouts implement QtQuick's documented behavior for common cases; extra-space
  distribution weights fill items by preferred size (StretchFactor and
  `Layout.preferred*` binding warnings from Qt are not present). GridLayout
  column maximum clamping is applied per item at placement time rather than
  propagating back into column widths.
- Input models a single mouse/pointer (no multi-touch pinch/rotation gestures),
  no IME/text-input composition, and no hover occlusion by plain non-handler
  items (all containing hover-capable handlers receive hover).
- Flickable has clamping/flick offsets but no momentum, rubber-band, or
  interactive drag state machine; ListView is a linear calculator (no delegate
  creation/recycling, no GridView/PathView).
- Animations interpolate numbers, colors, arrays and objects; strings/booleans
  switch at completion, and spring physics are not part of this crate.
