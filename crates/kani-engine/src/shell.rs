// SPDX-License-Identifier: AGPL-3.0-only
//! End-to-end shell bridge: `kani-runtime` QML loading, window manifest,
//! conversion to `kani-session` plans and per-window scene snapshots.
//!
//! This module ties the Quickshell-compatible QML runtime to the pure-Rust
//! session planner and renderer bridge without touching Qt or a display. The
//! live Wayland session is only involved when a frontend explicitly connects.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use kani_render::{Color, Scene};
use kani_runtime::{ManifestWindow, Runtime, RuntimeConfig, RuntimeManifest, Screen, WindowKind};
use kani_session::{
    ScreenInfo, SessionPlan, WindowConfig, WindowRole, region_to_input_region,
    wayland_spec_from_shell, window_config_from_wayland_spec,
};
use kani_shell::window::{Gravity, Region};
use kani_wayland::InputRegion;
use qml_runtime::{Engine, ObjectId, QmlValue};

use crate::bridge::{build_object_scene, build_window_scene};
use crate::preprocess::rewrite_qml_enums;
pub use qml_runtime::trace;

/// Whether `object` is `ancestor` itself or one of its descendants.
fn subtree_contains(engine: &Engine, ancestor: ObjectId, object: ObjectId) -> bool {
    let mut current = Some(object);
    let mut guard = 0usize;
    while let Some(id) = current {
        if id == ancestor {
            return true;
        }
        current = engine.parent(id);
        guard += 1;
        if guard > 4096 {
            return false;
        }
    }
    false
}

/// Convert a runtime screen description to a session `ScreenInfo`.
pub fn screen_info_from_runtime(screen: &Screen) -> ScreenInfo {
    let mut info = ScreenInfo::new(
        screen.name.clone(),
        screen.width.max(1) as u32,
        screen.height.max(1) as u32,
        if screen.scale > 0.0 {
            screen.scale as f32
        } else {
            1.0
        },
    );
    if screen.primary {
        info = info.primary();
    }
    info
}

/// Convert session screen metadata to the runtime `Quickshell.screens` model.
pub fn runtime_screen_from_info(screen: &ScreenInfo) -> Screen {
    Screen::new(
        screen.name.clone(),
        screen.width.max(1) as i32,
        screen.height.max(1) as i32,
        screen.scale.max(0.0) as f64,
        screen.primary,
    )
}

/// Parse screens from `KANI_SCREENS` (JSON array or `name:WxH[@scale]`) or
/// return one 1920x1080@1 primary headless screen.
pub fn screens_from_env() -> Vec<ScreenInfo> {
    if let Some(raw) = std::env::var_os("KANI_SCREENS") {
        let parsed = kani_runtime::parse_screens(&raw.to_string_lossy());
        if !parsed.is_empty() {
            return parsed.iter().map(screen_info_from_runtime).collect();
        }
    }
    vec![ScreenInfo::new("KANI-1", 1920, 1080, 1.0).primary()]
}

/// Build the default single-screen headless metadata.
pub fn default_screens() -> Vec<ScreenInfo> {
    vec![ScreenInfo::new("KANI-1", 1920, 1080, 1.0).primary()]
}

/// A configured QML shell backed by `kani-runtime`, able to load a shell
/// document, build its window manifest/session plan and snapshot each window
/// into an isolated scene.
pub struct ShellRuntime {
    runtime: Runtime,
    config: RuntimeConfig,
    base_dir: Option<PathBuf>,
    frame_dirty: bool,
    last_video_revision: u64,
    local_revision: u64,
    /// Bumped only on loads/reloads and explicit global marks. Folded into
    /// per-window revisions so a fresh engine generation (which replays
    /// identical stamp sequences) never collides with cached scenes from
    /// the previous generation. Video publications do NOT bump this.
    generation: u64,
    source_file: Option<PathBuf>,
    source_str: Option<String>,
    manifest_changed: bool,
    /// Per-window cached scenes keyed by (window object, size). A window
    /// whose engine subtree stamp and video folds are unchanged reuses its
    /// cached scene instead of rebuilding one every tick.
    scene_cache: BTreeMap<ObjectId, CachedWindowScene>,
    scenes_built_total: u64,
    scenes_reused_total: u64,
}

struct CachedWindowScene {
    revision: u64,
    width: Option<f32>,
    height: Option<f32>,
    scene: Scene,
    diagnostics: Vec<String>,
}

fn clear_runtime_frame_slots(runtime: &Runtime) {
    let engine = runtime.engine();
    for id in engine.object_ids() {
        if let Ok(QmlValue::Number(slot)) = engine.get_property(id, "__kaniFrameSlot") {
            let slot = slot.round() as u64;
            if slot != 0 {
                kani_runtime::state::clear_live_frame_slot(slot);
            }
        }
    }
}

impl Drop for ShellRuntime {
    fn drop(&mut self) {
        clear_runtime_frame_slots(&self.runtime);
    }
}

impl ShellRuntime {
    /// Create a shell runtime from a `RuntimeConfig`. The screens exposed to
    /// QML come from the config (`KANI_SCREENS` or one headless screen unless
    /// overridden with [`ShellRuntime::with_screens`]).
    pub fn new(config: RuntimeConfig) -> Self {
        let mut config = config;
        config.managed_reload = true;
        Self {
            runtime: Runtime::with_config(config.clone()),
            config,
            base_dir: None,
            frame_dirty: true,
            last_video_revision: 0,
            local_revision: 0,
            generation: 0,
            source_file: None,
            source_str: None,
            manifest_changed: false,
            scene_cache: BTreeMap::new(),
            scenes_built_total: 0,
            scenes_reused_total: 0,
        }
    }

    /// Create a shell runtime whose `Quickshell.screens` match `screens`.
    pub fn with_screens(config: RuntimeConfig, screens: &[ScreenInfo]) -> Self {
        let config = config.with_screens(
            screens
                .iter()
                .map(runtime_screen_from_info)
                .collect::<Vec<_>>(),
        );
        Self::new(config)
    }

    /// Load QML source text, applying the namespace enum preprocessor.
    ///
    /// Each generation is loaded into a fresh runtime and swapped in only on
    /// success, so a parse/load error leaves the previous root and services
    /// untouched.
    pub fn load_str(&mut self, source: &str) -> Result<ObjectId, qml_runtime::LoadError> {
        clear_runtime_frame_slots(&self.runtime);
        let mut new_runtime = crate::trace::timed("runtime_init", "", || {
            Runtime::with_config(self.config.clone())
        });
        new_runtime.engine_mut().set_flush_hooks_enabled(false);
        let rewritten = crate::trace::timed(
            "qml_enum_rewrite",
            &format!("source_len={}", source.len()),
            || rewrite_qml_enums(source),
        );
        let result = new_runtime.load_str(&rewritten);
        new_runtime.engine_mut().set_flush_hooks_enabled(true);
        match result {
            Ok(root) => {
                let frame_state = self.runtime.take_frame_state();
                new_runtime.restore_frame_state(frame_state);
                self.runtime = new_runtime;
                self.base_dir = None;
                self.source_file = None;
                self.source_str = Some(source.to_string());
                self.scene_cache.clear();
                self.generation = self.generation.wrapping_add(1).max(1);
                self.frame_dirty = true;
                self.local_revision = self.local_revision.wrapping_add(1);
                self.manifest_changed = true;
                self.last_video_revision =
                    crate::bridge::video_frame_revision(self.runtime.engine());
                Ok(root)
            }
            Err(err) => Err(err),
        }
    }

    /// Load a QML file, rewriting enum constants and tracking its directory
    /// for relative image sources and runtime path helpers.
    pub fn load_file(
        &mut self,
        path: impl AsRef<Path>,
    ) -> Result<ObjectId, qml_runtime::LoadError> {
        let path = path.as_ref();
        let parent = path.parent().map(Path::to_path_buf);
        clear_runtime_frame_slots(&self.runtime);
        let mut new_runtime = crate::trace::timed("runtime_init", "", || {
            Runtime::with_config(self.config.clone())
        });
        new_runtime.engine_mut().set_flush_hooks_enabled(false);
        let result = match std::fs::read_to_string(path) {
            Ok(source) => {
                if let Some(dir) = &parent {
                    new_runtime.set_shell_root(dir);
                }
                let rewritten = crate::trace::timed(
                    "qml_enum_rewrite",
                    &format!("source_len={}", source.len()),
                    || rewrite_qml_enums(&source),
                );
                new_runtime.load_str(&rewritten)
            }
            Err(_) => new_runtime.load_file(path),
        };
        new_runtime.engine_mut().set_flush_hooks_enabled(true);
        match result {
            Ok(root) => {
                let frame_state = self.runtime.take_frame_state();
                new_runtime.restore_frame_state(frame_state);
                self.runtime = new_runtime;
                self.base_dir = parent;
                self.source_file = Some(path.to_path_buf());
                self.source_str = None;
                self.scene_cache.clear();
                self.generation = self.generation.wrapping_add(1).max(1);
                self.frame_dirty = true;
                self.local_revision = self.local_revision.wrapping_add(1);
                self.manifest_changed = true;
                self.last_video_revision =
                    crate::bridge::video_frame_revision(self.runtime.engine());
                Ok(root)
            }
            Err(err) => Err(err),
        }
    }

    /// Whether a reload request is pending.
    pub fn reload_requested(&self) -> bool {
        self.runtime.reload_requested()
    }

    /// Consume a pending `Quickshell.reload()` request.
    pub fn take_reload_request(&mut self) -> bool {
        self.runtime.take_reload_request()
    }

    /// Reload the last loaded source transactionally and emit
    /// `Quickshell.reloadCompleted` / `reloadFailed` at the right time.
    pub fn reload_from_source(&mut self) -> Result<(), String> {
        let result = if let Some(path) = self.source_file.clone() {
            self.load_file(&path)
        } else if let Some(source) = self.source_str.clone() {
            self.load_str(&source)
        } else {
            return Err("no shell source loaded to reload".to_string());
        };
        match result {
            Ok(_) => {
                self.runtime.notify_reload_completed();
                self.flush();
                Ok(())
            }
            Err(err) => {
                let message = err.to_string();
                self.runtime.notify_reload_failed(message.clone());
                self.flush();
                Err(message)
            }
        }
    }

    /// Process a pending `Quickshell.reload()` request, if any.
    pub fn process_reload_request(&mut self) -> Option<Result<(), String>> {
        if self.runtime.take_reload_request() {
            Some(self.reload_from_source())
        } else {
            None
        }
    }

    /// Whether the manifest changed due to a reload since the last check.
    pub fn take_manifest_changed(&mut self) -> bool {
        std::mem::take(&mut self.manifest_changed)
    }

    /// Effective file-watcher enablement (`watchFiles`).
    pub fn watch_files_enabled(&self) -> bool {
        self.runtime.watch_files_enabled()
    }

    pub fn watch_files_setting(&self) -> (bool, bool) {
        self.runtime.watch_files_setting()
    }

    pub fn inhibit_reload_popup(&mut self) {
        self.runtime.inhibit_reload_popup();
    }

    pub fn reload_popup_inhibited(&self) -> bool {
        self.runtime.reload_popup_inhibited()
    }

    pub fn base_dir(&self) -> Option<&Path> {
        self.base_dir.as_deref()
    }

    pub fn runtime(&self) -> &Runtime {
        &self.runtime
    }

    pub fn runtime_mut(&mut self) -> &mut Runtime {
        &mut self.runtime
    }

    /// Deterministic memory reclaim pass for this shell runtime.
    pub fn reclaim_memory(&mut self) -> kani_runtime::serde_json::Value {
        self.runtime.reclaim_memory()
    }

    /// Start per-frame JSONL logging for this runtime.
    pub fn start_frame_log(&mut self, path: &str) -> Result<(), String> {
        self.runtime.start_frame_log(path)
    }

    pub fn stop_frame_log(&mut self) {
        self.runtime.stop_frame_log();
    }

    pub fn frame_log_status(&self) -> Option<(&str, u64, &str, bool)> {
        self.runtime.frame_log_status()
    }

    pub fn engine(&self) -> &Engine {
        self.runtime.engine()
    }

    pub fn engine_mut(&mut self) -> &mut Engine {
        self.runtime.engine_mut()
    }

    pub fn hit_test_in(&self, root: Option<ObjectId>, x: f64, y: f64) -> Option<ObjectId> {
        self.runtime.engine().hit_test_in(root, x, y)
    }

    pub fn mouse_press_in(
        &mut self,
        root: Option<ObjectId>,
        x: f64,
        y: f64,
        button: qml_runtime::PointerButton,
        modifiers: qml_runtime::InputModifiers,
    ) -> bool {
        self.runtime
            .engine_mut()
            .mouse_press_in(root, x, y, button, modifiers)
    }

    pub fn mouse_move_in(
        &mut self,
        root: Option<ObjectId>,
        x: f64,
        y: f64,
        buttons: u32,
        modifiers: qml_runtime::InputModifiers,
    ) -> bool {
        self.runtime
            .engine_mut()
            .mouse_move_in(root, x, y, buttons, modifiers)
    }

    pub fn mouse_release_in(
        &mut self,
        root: Option<ObjectId>,
        x: f64,
        y: f64,
        button: qml_runtime::PointerButton,
        modifiers: qml_runtime::InputModifiers,
    ) -> bool {
        self.runtime
            .engine_mut()
            .mouse_release_in(root, x, y, button, modifiers)
    }

    pub fn hover_in(&mut self, root: Option<ObjectId>, x: f64, y: f64) -> bool {
        self.runtime.engine_mut().hover_in(root, x, y)
    }

    pub fn wheel_in(
        &mut self,
        root: Option<ObjectId>,
        x: f64,
        y: f64,
        delta_x: f64,
        delta_y: f64,
        modifiers: qml_runtime::InputModifiers,
    ) -> bool {
        self.runtime
            .engine_mut()
            .wheel_in(root, x, y, delta_x, delta_y, modifiers)
    }

    pub fn pointer_leave_in(&mut self, root: Option<ObjectId>) {
        self.runtime.engine_mut().pointer_leave_in(root);
    }

    pub fn touch_begin_in(
        &mut self,
        root: Option<ObjectId>,
        id: u64,
        x: f64,
        y: f64,
        modifiers: qml_runtime::InputModifiers,
    ) -> bool {
        self.runtime
            .engine_mut()
            .touch_begin_in(root, id, x, y, modifiers)
    }

    pub fn touch_update(
        &mut self,
        id: u64,
        x: f64,
        y: f64,
        modifiers: qml_runtime::InputModifiers,
    ) -> bool {
        self.runtime.engine_mut().touch_update(id, x, y, modifiers)
    }

    pub fn touch_end(&mut self, id: u64) -> bool {
        self.runtime.engine_mut().touch_end(id)
    }

    pub fn touch_cancel(&mut self) -> bool {
        self.runtime.engine_mut().touch_cancel()
    }

    pub fn key_press_with_modifiers(
        &mut self,
        key: u32,
        text: &str,
        modifiers: qml_runtime::InputModifiers,
    ) -> bool {
        self.runtime
            .engine_mut()
            .key_press_with_modifiers(key, text, modifiers)
    }

    pub fn key_release_with_modifiers(
        &mut self,
        key: u32,
        text: &str,
        modifiers: qml_runtime::InputModifiers,
    ) -> bool {
        self.runtime
            .engine_mut()
            .key_release_with_modifiers(key, text, modifiers)
    }

    /// Exposed screens in session form.
    pub fn screens(&self) -> Vec<ScreenInfo> {
        self.runtime
            .screens()
            .iter()
            .map(screen_info_from_runtime)
            .collect()
    }

    /// Replace the screen list exposed to QML and used by the manifest plan.
    pub fn set_screens(&mut self, screens: &[ScreenInfo]) {
        let runtime_screens: Vec<Screen> = screens.iter().map(runtime_screen_from_info).collect();
        self.config.screens = Some(runtime_screens.clone());
        self.runtime.set_screens(runtime_screens);
    }

    /// Advance the QML runtime clock by `dt_ms`.
    pub fn tick(&mut self, dt_ms: f64) {
        let _ = self.process_reload_request();
        self.runtime.tick(dt_ms);
        self.refresh_video_revision();
    }

    /// Settle pending bindings.
    pub fn flush(&mut self) {
        self.runtime.engine_mut().flush();
        self.refresh_video_revision();
    }

    fn refresh_video_revision(&mut self) {
        let revision = crate::bridge::video_frame_revision(self.runtime.engine());
        if revision != self.last_video_revision {
            self.last_video_revision = revision;
            self.frame_dirty = true;
            self.local_revision = self.local_revision.wrapping_add(1);
            // Attribute the change to the exact media objects so only
            // their ancestor windows go stale.
            let changed = crate::bridge::video_objects_with_changed_frames(self.runtime.engine());
            for object in changed {
                self.runtime.engine_mut().note_video_dirty(object);
            }
        }
    }

    /// Per-window visual revision: the engine subtree stamp for `window`
    /// folded with the current sequences of every live video slot in that
    /// window's subtree, plus the host-local generation (loads/marks).
    /// Changes only when this window's visuals actually changed, so hosts
    /// can skip rebuilding/re-presenting unchanged windows while another
    /// window animates.
    pub fn window_revision(&mut self, window: ObjectId) -> u64 {
        self.refresh_video_revision();
        let engine = self.runtime.engine();
        let mut revision = engine.window_stamp(window);
        // Fold live video sequences for slots held inside this subtree.
        // Deliberately NOT folded with `local_revision`: that counter is a
        // global generation (video publications bump it), which would
        // dirty every window for every video elsewhere. Explicit global
        // marks go through `mark_frame_dirty`, which clears every window's
        // scene cache and presented record downstream instead.
        for (object, slot) in engine.video_frame_objects() {
            if !subtree_contains(engine, window, object) {
                continue;
            }
            if let Some(frame) = kani_runtime::state::live_frame(slot) {
                revision ^= frame
                    .sequence
                    .rotate_left(23)
                    .wrapping_add(slot.rotate_left(7));
            }
        }
        revision ^ self.generation.rotate_left(29)
    }

    /// Cumulative cached-scene counters for diagnostics/tests.
    pub fn scene_cache_stats(&self) -> (u64, u64) {
        (self.scenes_built_total, self.scenes_reused_total)
    }

    /// Drop all cached window scenes (next `window_scene` rebuilds).
    pub fn invalidate_scene_cache(&mut self) {
        self.scene_cache.clear();
    }

    /// Combined visual revision for scene caching: the engine frame
    /// revision folded with live video frame sequences and host-local
    /// dirty bumps (loads, explicit marks). Stable while nothing visual
    /// changed, so hosts can skip scene rebuilds and presents when idle.
    pub fn scene_revision(&mut self) -> u64 {
        self.refresh_video_revision();
        self.runtime.engine().frame_revision()
            ^ self.last_video_revision.rotate_left(23)
            ^ self.local_revision.rotate_left(41)
    }

    /// Whether any animation/behavior/transition/async work needs regular
    /// ticks right now (frame-paced ticking), regardless of timers.
    pub fn animations_active(&self) -> bool {
        self.runtime.engine().animations_active()
    }

    /// Milliseconds until the host must wake to stay on schedule: `0` when
    /// animations need frame pacing, otherwise the earliest running timer
    /// deadline, or `None` when fully idle (block until an event arrives;
    /// hosts may still cap the wait for polled IO/services).
    ///
    /// Kept for compatibility: infinite animations still report `0` here
    /// (they do need regular ticks), but hosts should prefer
    /// [`ShellRuntime::next_frame_deadline_ms`], which schedules infinite
    /// animations at their natural cadence instead of every 16ms.
    pub fn next_wakeup_deadline_ms(&mut self) -> Option<f64> {
        if self.animations_active() {
            return Some(0.0);
        }
        self.runtime.engine().next_timer_deadline_ms()
    }

    /// Milliseconds until the next frame deadline the engine actually
    /// needs (earliest timer / finite animation boundary / FrameAnimation
    /// step), or `None` when fully idle. Infinite animations do not force
    /// `0`; the host ticks them through its frame-callback pacing for the
    /// windows they dirty.
    pub fn next_frame_deadline_ms(&mut self) -> Option<f64> {
        self.refresh_video_revision();
        self.runtime.engine().next_frame_deadline_ms()
    }

    /// Runtime diagnostics (parse/load/type/evaluation).
    pub fn diagnostics(&self) -> &[qml_runtime::Diagnostic] {
        self.runtime.diagnostics()
    }

    /// Current window manifest for all instantiated shell windows.
    pub fn manifest(&self) -> RuntimeManifest {
        self.runtime.manifest()
    }

    /// Convert the current manifest into a `kani-session` plan using the
    /// supplied screens. Popup windows are kept in `entries` (with role
    /// `Popup` and anchor data) and in `popups`; `plan` holds the surfaces
    /// directly applicable through `Session::apply_plan`.
    pub fn session_plan(&self, screens: &[ScreenInfo]) -> ManifestSessionPlan {
        let manifest = self.manifest();
        let plan = manifest_session_plan(&manifest, Some(self.engine()), screens);
        crate::trace::phase(
            "manifest_session_plan",
            &format!(
                "entries={} popups={} plan_windows={}",
                plan.entries.len(),
                plan.popups.len(),
                plan.plan.windows.len()
            ),
        );
        plan
    }

    /// Snapshot one QML window object into an isolated scene. `width` and
    /// `height` override the window's own logical size when provided.
    ///
    /// The scene is cached per (window, size, per-window revision): when
    /// the window's own subtree stamp and video folds are unchanged the
    /// cached scene is returned without touching the bridge at all, which
    /// is what keeps a static window static while a sibling animates.
    /// (`&mut self` because the cache and counters are mutated; callers
    /// that only hold `&self` should use [`ShellRuntime::window_scene_uncached`].)
    pub fn window_scene(
        &mut self,
        window: ObjectId,
        width: Option<f32>,
        height: Option<f32>,
    ) -> (Scene, Vec<String>) {
        self.refresh_video_revision();
        let revision = self.window_revision(window);
        if let Some(cached) = self.scene_cache.get(&window) {
            if cached.revision == revision && cached.width == width && cached.height == height {
                self.scenes_reused_total += 1;
                return (cached.scene.clone(), cached.diagnostics.clone());
            }
        }
        let (scene, diagnostics) = build_window_scene(
            self.engine(),
            window,
            width,
            height,
            self.base_dir.as_deref(),
        );
        self.scenes_built_total += 1;
        self.scene_cache.insert(
            window,
            CachedWindowScene {
                revision,
                width,
                height,
                scene: scene.clone(),
                diagnostics: diagnostics.clone(),
            },
        );
        (scene, diagnostics)
    }

    /// Uncached snapshot (previous `window_scene` behaviour) for callers
    /// holding only a shared reference.
    pub fn window_scene_uncached(
        &self,
        window: ObjectId,
        width: Option<f32>,
        height: Option<f32>,
    ) -> (Scene, Vec<String>) {
        build_window_scene(
            self.engine(),
            window,
            width,
            height,
            self.base_dir.as_deref(),
        )
    }

    /// Snapshot a specific QML object subtree into an isolated scene.
    pub fn object_scene(&self, object: ObjectId) -> (Scene, Vec<String>) {
        build_object_scene(self.engine(), object, self.base_dir.as_deref())
    }

    /// Consumes the visual-dirty flag, including video frame sequence
    /// updates that occurred in live media slots.
    pub fn take_frame_dirty(&mut self) -> bool {
        let engine_dirty = self.runtime.engine_mut().take_frame_dirty();
        self.refresh_video_revision();
        let dirty = engine_dirty || self.frame_dirty;
        self.frame_dirty = false;
        dirty
    }

    /// Marks all windows as needing another frame (for example a host-injected
    /// video frame update). Clears every cached scene; hosts that key
    /// presents on [`ShellRuntime::window_revision`] should also call
    /// their host-side cache invalidation (the live loop does this via
    /// `ShellHost::invalidate_presented` on reload paths, and the global
    /// engine dirty flag still forces the next tick's presents).
    pub fn mark_frame_dirty(&mut self) {
        self.frame_dirty = true;
        self.local_revision = self.local_revision.wrapping_add(1);
        self.generation = self.generation.wrapping_add(1).max(1);
        self.scene_cache.clear();
        // Attribute the global bump to every existing object so per-window
        // stamps advance too (new windows read stamp 0 and are stale by
        // construction in the host presentation check).
        let engine = self.runtime.engine_mut();
        engine.mark_frame_dirty();
    }

    /// Mark one window's subtree dirty (host-injected changes, e.g. a video
    /// frame for a specific media object).
    pub fn mark_window_dirty(&mut self, window: ObjectId) {
        self.runtime.engine_mut().note_video_dirty(window);
        self.frame_dirty = true;
        self.scene_cache.remove(&window);
    }

    pub fn set_flush_hooks(&mut self, enabled: bool) {
        self.runtime.engine_mut().set_flush_hooks_enabled(enabled);
    }

    /// Set the resolved surface geometry of a shell window object so QML
    /// bindings (for example `parent.width` and anchors) see the same size as
    /// the renderer. Called by the live host before each scene snapshot.
    pub fn set_window_size(&mut self, window: ObjectId, width: u32, height: u32) {
        // Skip unchanged assignments: the host asks every frame, and even
        // equal-value writes cost a property lookup each.
        let engine = self.runtime.engine_mut();
        let current = |engine: &Engine, name: &str| {
            engine
                .get_property(window, name)
                .ok()
                .and_then(|value| value.as_f64())
        };
        if current(engine, "width") != Some(width as f64) {
            let _ = engine.set_property(window, "width", width as f64);
        }
        if current(engine, "height") != Some(height as f64) {
            let _ = engine.set_property(window, "height", height as f64);
        }
    }

    /// Access host-injected FileView virtual contents (after reload/writes).
    pub fn file_contents(&self, path: &str) -> Option<String> {
        self.runtime.file_contents(path)
    }
}

/// Popup anchoring metadata projected from a `PopupWindow` QML object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PopupAnchorData {
    pub anchor_x: i32,
    pub anchor_y: i32,
    pub anchor_width: u32,
    pub anchor_height: u32,
    pub anchor_gravity: Gravity,
    pub popup_gravity: Gravity,
    pub offset_x: i32,
    pub offset_y: i32,
    pub grab: bool,
    /// QML object id of the window the popup is anchored to, when known.
    pub parent_object: Option<ObjectId>,
}

impl Default for PopupAnchorData {
    fn default() -> Self {
        Self {
            anchor_x: 0,
            anchor_y: 0,
            anchor_width: 0,
            anchor_height: 0,
            anchor_gravity: Gravity::None,
            popup_gravity: Gravity::None,
            offset_x: 0,
            offset_y: 0,
            grab: false,
            parent_object: None,
        }
    }
}

/// One manifest window converted to a session configuration.
#[derive(Debug, Clone, PartialEq)]
pub struct PlannedWindow {
    pub object: ObjectId,
    pub kind: WindowKind,
    pub role: WindowRole,
    pub config: WindowConfig,
    /// Window background color parsed from the QML `color` property.
    pub background: Option<Color>,
    /// Popup anchor data (only for `WindowRole::Popup` entries).
    pub popup: Option<PopupAnchorData>,
}

/// Result of converting a QML shell manifest into a session plan.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ManifestSessionPlan {
    /// Every manifest window, in deterministic object-id order, including
    /// popups. `config.role` preserves `WindowRole::Popup`.
    pub entries: Vec<PlannedWindow>,
    /// Surfaces applicable through `Session::apply_plan` (non-popup windows).
    pub plan: SessionPlan,
    /// Popup entries with anchor data (also present in `entries`).
    pub popups: Vec<PlannedWindow>,
    pub screens: Vec<ScreenInfo>,
}

impl ManifestSessionPlan {
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn entry_for_object(&self, object: ObjectId) -> Option<&PlannedWindow> {
        self.entries.iter().find(|entry| entry.object == object)
    }

    pub fn entry_for_key(&self, key: &kani_session::WindowKey) -> Option<&PlannedWindow> {
        self.entries.iter().find(|entry| entry.config.key() == *key)
    }

    /// Counts per role in `entries`.
    pub fn role_counts(&self) -> std::collections::BTreeMap<WindowRole, usize> {
        let mut counts = std::collections::BTreeMap::new();
        for entry in &self.entries {
            *counts.entry(entry.role).or_insert(0) += 1;
        }
        counts
    }
}

/// Map a manifest role string/kind to a `kani-session` window role.
pub fn role_from_manifest(window: &ManifestWindow) -> WindowRole {
    if window.kind == WindowKind::Popup {
        return WindowRole::Popup;
    }
    match window.role.as_str() {
        "bar" | "panel" => WindowRole::Bar,
        "dock" => WindowRole::Dock,
        "wallpaper" => WindowRole::Wallpaper,
        "visualizer" => WindowRole::Visualizer,
        "corners" | "corner" | "cornertrigger" => WindowRole::ScreenCorner,
        "notch" => WindowRole::Notch,
        // Layer-surface menus, OSDs, notifications, CRT and floating windows
        // are free-standing utility surfaces; only xdg PopupWindow maps to
        // WindowRole::Popup (which needs an explicit parent window).
        _ => WindowRole::Utility,
    }
}

fn value_number(engine: &Engine, object: ObjectId, name: &str) -> Option<f64> {
    engine
        .get_property(object, name)
        .ok()
        .and_then(|value| value.as_f64())
}

fn value_bool(engine: &Engine, object: ObjectId, name: &str) -> Option<bool> {
    engine
        .get_property(object, name)
        .ok()
        .map(|value| value.is_truthy())
}

fn read_rect(engine: &Engine, value: &QmlValue) -> Option<(f32, f32, f32, f32)> {
    match value {
        QmlValue::Map(map) => {
            let get = |name: &str| map.get(name).and_then(QmlValue::as_f64).unwrap_or(0.0) as f32;
            Some((
                get("x"),
                get("y"),
                get("width").max(0.0),
                get("height").max(0.0),
            ))
        }
        QmlValue::Array(items) if items.len() >= 4 => Some((
            items[0].as_f64().unwrap_or(0.0) as f32,
            items[1].as_f64().unwrap_or(0.0) as f32,
            items[2].as_f64().unwrap_or(0.0).max(0.0) as f32,
            items[3].as_f64().unwrap_or(0.0).max(0.0) as f32,
        )),
        QmlValue::Object(id) => {
            let x = value_number(engine, *id, "x").unwrap_or(0.0) as f32;
            let y = value_number(engine, *id, "y").unwrap_or(0.0) as f32;
            let width = value_number(engine, *id, "width").unwrap_or(0.0).max(0.0) as f32;
            let height = value_number(engine, *id, "height").unwrap_or(0.0).max(0.0) as f32;
            Some((x, y, width, height))
        }
        _ => None,
    }
}

/// Read a QML `Region` (or plain rect-like value) into a `kani-shell` region.
pub fn read_region_value(engine: &Engine, object: ObjectId, property: &str) -> Option<Region> {
    let value = engine.get_property(object, property).ok()?;
    read_region_from_value(engine, &value)
}

/// Convert a QML `Region` value (object/map/array) into a `kani-shell` region.
pub fn read_region_from_value(engine: &Engine, value: &QmlValue) -> Option<Region> {
    match value {
        QmlValue::Undefined | QmlValue::Null => None,
        QmlValue::Object(id) => {
            let mut rects = Vec::new();
            if let Ok(QmlValue::Array(items)) = engine.get_property(*id, "rects") {
                for item in &items {
                    if let Some((x, y, w, h)) = read_rect(engine, item) {
                        if w > 0.0 && h > 0.0 {
                            rects.push((
                                x.round() as i32,
                                y.round() as i32,
                                w.round() as i32,
                                h.round() as i32,
                            ));
                        }
                    }
                }
            }
            if rects.is_empty() {
                let x = value_number(engine, *id, "x").unwrap_or(0.0) as i32;
                let y = value_number(engine, *id, "y").unwrap_or(0.0) as i32;
                let width = value_number(engine, *id, "width").unwrap_or(0.0) as i32;
                let height = value_number(engine, *id, "height").unwrap_or(0.0) as i32;
                if width > 0 && height > 0 {
                    rects.push((x, y, width, height));
                }
            }
            Some(Region { rects })
        }
        QmlValue::Map(_) | QmlValue::Array(_) => {
            let mut rects = Vec::new();
            if let Some((x, y, w, h)) = read_rect(engine, value) {
                if w > 0.0 && h > 0.0 {
                    rects.push((
                        x.round() as i32,
                        y.round() as i32,
                        w.round() as i32,
                        h.round() as i32,
                    ));
                }
            }
            Some(Region { rects })
        }
        _ => None,
    }
}

fn gravity_from_edges(edges: i64) -> Gravity {
    // kani-runtime `Edges`: Left=1, Right=2, Top=4, Bottom=8.
    match edges {
        4 => Gravity::Top,
        8 => Gravity::Bottom,
        1 => Gravity::Left,
        2 => Gravity::Right,
        5 => Gravity::TopLeft,
        6 => Gravity::TopRight,
        9 => Gravity::BottomLeft,
        10 => Gravity::BottomRight,
        _ => Gravity::None,
    }
}

fn gravity_from_number(value: i64) -> Gravity {
    match value {
        1 => Gravity::Top,
        2 => Gravity::Bottom,
        3 => Gravity::Left,
        4 => Gravity::Right,
        5 => Gravity::TopLeft,
        6 => Gravity::TopRight,
        7 => Gravity::BottomLeft,
        8 => Gravity::BottomRight,
        _ => Gravity::None,
    }
}

fn find_ancestor_window(engine: &Engine, object: ObjectId) -> Option<ObjectId> {
    let mut current = Some(object);
    let mut guard = 0;
    while let Some(id) = current {
        guard += 1;
        if guard > 512 {
            return None;
        }
        if engine
            .type_name(id)
            .is_some_and(crate::bridge::is_window_type)
        {
            return Some(id);
        }
        current = engine.parent(id);
    }
    None
}

/// Read popup anchor data from a `PopupWindow` QML object.
pub fn read_popup_anchor(engine: &Engine, window: ObjectId) -> PopupAnchorData {
    let mut data = PopupAnchorData::default();
    data.grab = value_bool(engine, window, "grabFocus").unwrap_or(true);

    // Newer anchor grouped object: anchor.rect / anchor.gravity / anchor.item.
    let anchor_group = engine.group_object(window, "anchor");
    if let Some(group) = anchor_group {
        if let Ok(QmlValue::Object(parent)) = engine.get_property(group, "item") {
            data.parent_object = find_ancestor_window(engine, parent).or(Some(parent));
        }
        if let Ok(value) = engine.get_property(group, "rect") {
            if let Some((x, y, w, h)) = read_rect(engine, &value) {
                data.anchor_x = x.round() as i32;
                data.anchor_y = y.round() as i32;
                data.anchor_width = w.round().max(0.0) as u32;
                data.anchor_height = h.round().max(0.0) as u32;
            } else if let QmlValue::Object(rect_id) = value {
                if let Some((x, y, w, h)) = read_rect(engine, &QmlValue::Object(rect_id)) {
                    data.anchor_x = x.round() as i32;
                    data.anchor_y = y.round() as i32;
                    data.anchor_width = w.round().max(0.0) as u32;
                    data.anchor_height = h.round().max(0.0) as u32;
                }
            }
        }
        if let Some(rect_group) = engine.group_object(group, "rect") {
            if let Some(x) = value_number(engine, rect_group, "x") {
                data.anchor_x = x.round() as i32;
            }
            if let Some(y) = value_number(engine, rect_group, "y") {
                data.anchor_y = y.round() as i32;
            }
            if let Some(width) = value_number(engine, rect_group, "width") {
                data.anchor_width = width.round().max(0.0) as u32;
            }
            if let Some(height) = value_number(engine, rect_group, "height") {
                data.anchor_height = height.round().max(0.0) as u32;
            }
        }
        let gravity = engine
            .get_property(group, "gravity")
            .ok()
            .and_then(|value| value.as_f64())
            .map(|value| gravity_from_edges(value.round() as i64))
            .unwrap_or(Gravity::None);
        data.anchor_gravity = gravity;
        data.popup_gravity = gravity;
    }

    // Legacy/simple properties on PopupWindow itself.
    if let Ok(value) = engine.get_property(window, "anchorRect") {
        if let Some((x, y, w, h)) = read_rect(engine, &value) {
            data.anchor_x = x.round() as i32;
            data.anchor_y = y.round() as i32;
            data.anchor_width = w.round().max(0.0) as u32;
            data.anchor_height = h.round().max(0.0) as u32;
        }
    }
    let anchor_gravity = value_number(engine, window, "anchorGravity").unwrap_or(0.0);
    let popup_gravity = value_number(engine, window, "popupGravity").unwrap_or(0.0);
    if anchor_gravity != 0.0 {
        data.anchor_gravity = gravity_from_number(anchor_gravity.round() as i64);
    }
    if popup_gravity != 0.0 {
        data.popup_gravity = gravity_from_number(popup_gravity.round() as i64);
    }
    if let Ok(offset) = engine.get_property(window, "offset") {
        if let Some((x, y, _, _)) = read_rect(engine, &offset) {
            data.offset_x = x.round() as i32;
            data.offset_y = y.round() as i32;
        }
    }
    if data.parent_object.is_none() {
        if let Ok(QmlValue::Object(parent)) = engine.get_property(window, "parentWindow") {
            data.parent_object = find_ancestor_window(engine, parent).or(Some(parent));
        }
    }
    data
}

fn instance_base(window: &ManifestWindow, role: WindowRole) -> String {
    window
        .id_name
        .as_deref()
        .filter(|name| {
            !name.is_empty() && !matches!(*name, "root" | "strip" | "popup" | "win" | "window")
        })
        .map(str::to_string)
        .unwrap_or_else(|| role.default_instance().to_string())
}

/// Convert one manifest window to a `kani-session` `WindowConfig`, reading
/// masks and popup anchor details from the QML engine when available.
pub fn window_config_from_manifest(
    window: &ManifestWindow,
    engine: Option<&Engine>,
    screens: &[ScreenInfo],
) -> WindowConfig {
    let role = role_from_manifest(window);
    let spec = &window.spec;
    let wayland = wayland_spec_from_shell(spec);
    let mut config = window_config_from_wayland_spec(role, &wayland);
    config.screen = spec.output.clone();
    config.namespace = spec.namespace.clone();
    config.xdg = wayland.xdg;
    config.layer = wayland.layer;
    config.anchors = wayland.anchors;
    config.size = spec.size;
    config.margins = wayland.margins;
    config.exclusive_zone = spec.exclusive_zone;
    config.keyboard_interactivity = wayland.keyboard_interactivity;
    config.focusable = spec.focusable;
    config.visible = spec.visible;
    // The runtime manifest exposes scale 1.0 when unspecified; leave `None`
    // so the session follows the assigned screen's DPR instead of pinning 1.0.
    config.scale = if (spec.scale - 1.0).abs() < 1e-6 {
        None
    } else {
        Some(spec.scale)
    };
    if config.screen.is_none() && screens.len() == 1 && role != WindowRole::Popup {
        // Keep unassigned layer windows on the single available output.
        config.screen = Some(screens[0].name.clone());
    }

    let engine_mask = engine.and_then(|engine| read_region_value(engine, window.object, "mask"));
    let mask = engine_mask
        .or_else(|| spec.mask.clone())
        .map(|region| region_to_input_region(&region));
    if let Some(mask) = mask {
        if !matches!(mask, InputRegion::Full) {
            config.mask = Some(mask);
        }
    }
    if role == WindowRole::Utility {
        // Free-standing xdg windows follow role defaults, keeping the spec.
        config.pause_on_fullscreen = false;
    }
    config
}

fn manifest_background(window: &ManifestWindow) -> Option<Color> {
    let text = window.spec.background.trim();
    if text.is_empty() || text.eq_ignore_ascii_case("transparent") {
        return None;
    }
    Color::parse(text).ok()
}

/// Pure conversion from a `kani-runtime` manifest to a session plan. Masks
/// and popup anchor details are read from `engine` when supplied.
pub fn manifest_session_plan(
    manifest: &RuntimeManifest,
    engine: Option<&Engine>,
    screens: &[ScreenInfo],
) -> ManifestSessionPlan {
    let mut out = ManifestSessionPlan {
        entries: Vec::new(),
        plan: SessionPlan::new(),
        popups: Vec::new(),
        screens: screens.to_vec(),
    };
    let mut used_keys: BTreeSet<kani_session::WindowKey> = BTreeSet::new();
    let mut windows: Vec<&ManifestWindow> = manifest.windows.iter().collect();
    windows.sort_by_key(|window| window.object.0);

    for window in windows {
        let role = role_from_manifest(window);
        let mut config = window_config_from_manifest(window, engine, screens);
        let base = instance_base(window, role);
        let mut instance = base.clone();
        let mut suffix = 2usize;
        while used_keys.contains(&kani_session::WindowKey::new(
            role,
            config.screen.clone(),
            instance.clone(),
        )) {
            instance = format!("{base}-{suffix}");
            suffix += 1;
        }
        config.instance = instance;

        let popup = if role == WindowRole::Popup {
            Some(match engine {
                Some(engine) => read_popup_anchor(engine, window.object),
                None => PopupAnchorData {
                    grab: window.spec.focusable,
                    ..PopupAnchorData::default()
                },
            })
        } else {
            None
        };

        let key = config.key();
        used_keys.insert(key);
        let entry = PlannedWindow {
            object: window.object,
            kind: window.kind,
            role,
            background: manifest_background(window),
            popup,
            config,
        };
        if role == WindowRole::Popup {
            out.popups.push(entry.clone());
        } else {
            out.plan.push(entry.config.clone());
        }
        out.entries.push(entry);
    }
    out
}

/// Pure manifest helper without an engine (no QML mask/popup probing).
pub fn manifest_session_plan_pure(
    manifest: &RuntimeManifest,
    screens: &[ScreenInfo],
) -> ManifestSessionPlan {
    manifest_session_plan(manifest, None, screens)
}

// Keep `region_to_input_region` re-exported for callers converting their own
// `kani-shell` regions alongside manifest plans.
pub use kani_session::region_to_input_region as region_to_wayland_input;

// ---------------------------------------------------------------------------
// Host-facing runtime helpers (SDK reload lifecycle, watchFiles, signals)
// ---------------------------------------------------------------------------

fn quickshell_object(engine: &Engine) -> Option<ObjectId> {
    engine
        .global_value("Quickshell")
        .and_then(|value| value.as_object())
        .or_else(|| {
            engine
                .object_ids()
                .into_iter()
                .find(|id| engine.type_name(*id) == Some("Quickshell"))
        })
}

/// Install the complete Quickshell/Kabuto runtime layer into an existing
/// engine (used by the SDK `QmlDocument` host).
pub fn install_runtime_hooks(engine: &mut Engine, config: RuntimeConfig) {
    kani_runtime::install_into_engine(engine, config);
}

/// SDK-facing helper: install the runtime layer configured with the host's
/// screens and environment, with reload completion managed by the SDK host.
pub fn install_sdk_runtime_hooks(
    engine: &mut Engine,
    screens: &[ScreenInfo],
    env: &std::collections::BTreeMap<String, String>,
) {
    let mut config = RuntimeConfig::isolated();
    config.screens = Some(
        screens
            .iter()
            .map(runtime_screen_from_info)
            .collect::<Vec<_>>(),
    );
    config.env = env.clone();
    config.managed_reload = true;
    kani_runtime::install_into_engine(engine, config);
}

/// Consume a pending `Quickshell.reload()` / programmatic reload request.
pub fn runtime_take_reload_request(engine: &mut Engine) -> bool {
    let Some(quickshell) = quickshell_object(engine) else {
        return false;
    };
    let pending = engine
        .get_property(quickshell, "__reloadRequested")
        .ok()
        .map(|value| value.is_truthy())
        .unwrap_or(false);
    if pending {
        let _ = engine.set_property(quickshell, "__reloadRequested", QmlValue::Bool(false));
    }
    pending
}

/// Programmatically queue a reload request on the QML `Quickshell` singleton.
pub fn runtime_request_reload(engine: &mut Engine) -> bool {
    let Some(quickshell) = quickshell_object(engine) else {
        return false;
    };
    let count = engine
        .get_property(quickshell, "__reloadCount")
        .ok()
        .and_then(|value| value.as_f64())
        .unwrap_or(0.0)
        + 1.0;
    let _ = engine.set_property(quickshell, "__reloadCount", QmlValue::Number(count));
    let _ = engine.set_property(quickshell, "__reloadRequested", QmlValue::Bool(true));
    true
}

/// Emit `Quickshell.reloadCompleted` on the current generation.
pub fn runtime_notify_reload_completed(engine: &mut Engine) {
    let Some(quickshell) = quickshell_object(engine) else {
        return;
    };
    let completed = engine
        .get_property(quickshell, "__reloadCompletedCount")
        .ok()
        .and_then(|value| value.as_f64())
        .unwrap_or(0.0)
        + 1.0;
    let _ = engine.set_property(
        quickshell,
        "__reloadCompletedCount",
        QmlValue::Number(completed),
    );
    let _ = engine.set_property(quickshell, "__reloadRequested", QmlValue::Bool(false));
    let _ = engine.set_property(
        quickshell,
        "__lastReloadError",
        QmlValue::String(String::new()),
    );
    let _ = engine.emit_signal(quickshell, "reloadCompleted", Vec::new());
    engine.flush();
}

/// Emit `Quickshell.reloadFailed` while keeping the previous generation.
pub fn runtime_notify_reload_failed(engine: &mut Engine, message: &str) {
    let Some(quickshell) = quickshell_object(engine) else {
        return;
    };
    let failed = engine
        .get_property(quickshell, "__reloadFailedCount")
        .ok()
        .and_then(|value| value.as_f64())
        .unwrap_or(0.0)
        + 1.0;
    let _ = engine.set_property(quickshell, "__reloadFailedCount", QmlValue::Number(failed));
    let _ = engine.set_property(quickshell, "__reloadRequested", QmlValue::Bool(false));
    let _ = engine.set_property(
        quickshell,
        "__lastReloadError",
        QmlValue::String(message.to_string()),
    );
    let _ = engine.emit_signal(
        quickshell,
        "reloadFailed",
        vec![QmlValue::String(message.to_string())],
    );
    engine.flush();
}

/// Inhibit the reload popup and return the resulting flag.
pub fn runtime_inhibit_reload_popup(engine: &mut Engine) -> bool {
    let Some(quickshell) = quickshell_object(engine) else {
        return false;
    };
    let _ = engine.set_property(quickshell, "__reloadPopupInhibited", QmlValue::Bool(true));
    true
}

/// Whether the reload popup has been inhibited on this engine.
pub fn runtime_reload_popup_inhibited(engine: &Engine) -> bool {
    quickshell_object(engine)
        .and_then(|quickshell| {
            engine
                .get_property(quickshell, "__reloadPopupInhibited")
                .ok()
        })
        .map(|value| value.is_truthy())
        .unwrap_or(false)
}

/// `(watchFiles, explicitly-set)` from the QML `Quickshell` singleton.
pub fn runtime_watch_files(engine: &Engine) -> (bool, bool) {
    let Some(quickshell) = quickshell_object(engine) else {
        return (false, false);
    };
    let value = engine
        .get_property(quickshell, "watchFiles")
        .ok()
        .map(|value| value.is_truthy())
        .unwrap_or(false);
    let explicit = engine
        .get_property(quickshell, "__watchFilesExplicit")
        .ok()
        .map(|value| value.is_truthy())
        .unwrap_or(false);
    (value, explicit)
}
