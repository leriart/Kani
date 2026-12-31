// SPDX-License-Identifier: AGPL-3.0-only
//! Deterministic headless soak and leak-regression suite.
//!
//! Every workload runs a fixed iteration count with no wall-clock assertions:
//! engine create/destroy and reload cycles, container churn (`Loader` /
//! `Repeater` / `ListModel`), `kani-runtime` registration/load/destroy cycles,
//! `IpcRegistry` churn, `kani-session` plan reload cycles, `kani-wm` state
//! updates and a bounded set of real Kani/Kabuto fixtures.
//!
//! Object, binding, surface-pool and WM collection counts are asserted against
//! deterministic baselines. Process RSS is sampled from `/proc/self/status`
//! with a generous growth allowance for noisy allocators/hosts.

use std::cell::RefCell;
use std::fs;
use std::path::PathBuf;
use std::rc::Rc;

use kani_runtime::{Runtime, RuntimeConfig, Screen};
use kani_session::{KabutoConfig, ScreenInfo, Session, WindowRole, kabuto_plan};
use kani_shell::io::{IpcHandler, IpcRegistry};
use kani_wm::{
    FocusState, ProviderEvent, ProviderSnapshot, Screen as WmScreen, StaticProvider, Toplevel,
    WindowManagerService, Windowset, WindowsetProjection,
};
use qml_runtime::{Engine, EngineConfig, Severity};
use serde::{Deserialize, Serialize};

use crate::corpus::{CorpusRoot, kani_root, locate_kabuto_root};
use crate::report::{CheckStatus, ConformanceCheck, ConformanceReport, SoakReport};

/// Small QML document used for the engine lifecycle soak.
pub const SMALL_ENGINE_SOURCE: &str = r#"
import QtQuick
Item {
    id: root
    property int input: 10
    property int doubled: input * 2
    property int ticks: 0
    Timer {
        interval: 16
        repeat: true
        running: true
        onTriggered: root.ticks += 1
    }
    Item { width: root.doubled; height: 4 }
}
"#;

/// QML document exercising Loader, Repeater, ListModel and bindings.
pub const CONTAINER_SOURCE: &str = r#"
import QtQuick
Item {
    id: root
    property bool loaded
    property int count
    property int ticks
    Component {
        id: comp
        Item {
            property int marker: 1
            Component.onCompleted: root.ticks += 1
        }
    }
    Loader {
        id: loader
        active: root.loaded
        sourceComponent: comp
    }
    ListModel {
        id: rows
        ListElement { name: "a" }
        ListElement { name: "b" }
    }
    Repeater {
        id: lmRep
        model: rows
        delegate: Component { Item { property string label: name } }
    }
    Repeater {
        id: numRep
        model: root.count
        delegate: Component { Item { property int idx: index } }
    }
    function appendRow(name) { rows.append({ name: name }); }
    function clearRows() { rows.clear(); }
    function reloadLoader() { loader.reload(); }
}
"#;

/// QML document loaded through the Quickshell/Kabuto runtime layer.
pub const RUNTIME_SOURCE: &str = r#"
import QtQuick
import Quickshell
import Quickshell.Io
ShellRoot {
    id: root
    property int value: 2
    property int computed: value * 3
    IpcHandler {
        id: ipc
        target: "soak"
        function ping() { return "pong" }
    }
    Timer {
        interval: 10
        repeat: true
        running: true
        onTriggered: root.value += 1
    }
    Variants {
        id: variants
        model: Quickshell.screens
        delegate: Item { property string screenName: modelData.name }
    }
    Loader {
        active: true
        sourceComponent: Component { Item { property int marker: 7 } }
    }
}
"#;

/// Iteration counts for a soak run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SoakConfig {
    pub iterations: usize,
    pub real_fixture_iterations: usize,
}

impl Default for SoakConfig {
    fn default() -> Self {
        Self::quick(100)
    }
}

impl SoakConfig {
    pub fn quick(iterations: usize) -> Self {
        Self {
            iterations: iterations.max(1),
            real_fixture_iterations: 3,
        }
    }

    pub fn long() -> Self {
        Self {
            iterations: 500,
            real_fixture_iterations: 5,
        }
    }

    pub fn with_real_fixture_iterations(mut self, iterations: usize) -> Self {
        self.real_fixture_iterations = iterations.max(1);
        self
    }
}

/// Deterministic counters exposed by `qml-runtime`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct EngineCounts {
    pub objects: usize,
    pub bindings: usize,
    pub timers: usize,
    pub diagnostics: usize,
    pub errors: usize,
}

/// Snapshot the bounded counters exposed by [`Engine`].
pub fn engine_counts(engine: &Engine) -> EngineCounts {
    let ids = engine.object_ids();
    let timers = ids
        .iter()
        .filter(|id| engine.type_name(**id) == Some("Timer"))
        .count();
    let diagnostics = engine.diagnostics();
    let errors = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity == Severity::Error)
        .count();
    EngineCounts {
        objects: ids.len(),
        bindings: engine.bindings().len(),
        timers,
        diagnostics: diagnostics.len(),
        errors,
    }
}

/// Parse `VmRSS` from synthetic or live `/proc/<pid>/status` text.
pub fn parse_vm_rss_kb(status: &str) -> Option<u64> {
    for line in status.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        if key.trim() == "VmRSS" {
            return value
                .split_whitespace()
                .next()
                .and_then(|number| number.parse::<u64>().ok());
        }
    }
    None
}

/// Parse `VmHWM` (peak RSS) from synthetic or live `/proc/<pid>/status` text.
pub fn parse_vm_hwm_kb(status: &str) -> Option<u64> {
    for line in status.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        if key.trim() == "VmHWM" {
            return value
                .split_whitespace()
                .next()
                .and_then(|number| number.parse::<u64>().ok());
        }
    }
    None
}

/// Read the current process RSS in kB from `/proc/self/status` (Linux only).
pub fn read_self_rss_kb() -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
        fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|text| parse_vm_rss_kb(&text))
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

/// Generous, noise-safe RSS growth allowance used by soak checks.
///
/// Allows +50 % of the starting RSS or 64 MiB, whichever is larger. The goal is
/// to catch unbounded per-iteration leaks without failing on allocator caches
/// or concurrent test noise.
pub fn rss_growth_allowance_kb(baseline_kb: u64) -> u64 {
    baseline_kb / 2 + 64 * 1024
}

/// Outcome of a soak run, serializable for CLI/CI reports.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SoakOutcome {
    pub config: SoakConfig,
    pub report: ConformanceReport,
    pub rss_before_kb: Option<u64>,
    pub rss_after_kb: Option<u64>,
}

impl SoakOutcome {
    pub fn passed(&self) -> bool {
        self.report.status() == CheckStatus::Pass
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("soak outcome is serializable")
    }

    pub fn render_summary(&self) -> String {
        let mut out = self.report.render_markdown();
        match (self.rss_before_kb, self.rss_after_kb) {
            (Some(before), Some(after)) => {
                out.push_str(&format!(
                    "RSS: {before} kB -> {after} kB (allowance +{} kB)\n",
                    rss_growth_allowance_kb(before)
                ));
            }
            _ => out.push_str("RSS: unavailable\n"),
        }
        out
    }
}

fn soak_engine_cycle(iterations: usize) -> Result<String, String> {
    let mut baseline: Option<EngineCounts> = None;
    for iteration in 0..iterations {
        let mut engine = Engine::new();
        let root = engine
            .load_str(SMALL_ENGINE_SOURCE)
            .map_err(|error| format!("iteration {iteration}: load failed: {error}"))?;
        engine.tick(16.0);
        let doubled = engine
            .get_property(root, "doubled")
            .map_err(|error| format!("iteration {iteration}: get doubled: {error}"))?;
        if doubled.as_f64() != Some(20.0) {
            return Err(format!("iteration {iteration}: doubled = {doubled:?}"));
        }
        let ticks = engine
            .get_property(root, "ticks")
            .map_err(|error| format!("iteration {iteration}: get ticks: {error}"))?;
        if ticks.as_f64().unwrap_or(0.0) < 1.0 {
            return Err(format!("iteration {iteration}: timer did not fire: {ticks:?}"));
        }
        let counts = engine_counts(&engine);
        if counts.errors > 0 {
            return Err(format!(
                "iteration {iteration}: {} error diagnostic(s): {:?}",
                counts.errors,
                engine
                    .diagnostics()
                    .iter()
                    .filter(|diagnostic| diagnostic.severity == Severity::Error)
                    .map(|diagnostic| diagnostic.message.as_str())
                    .collect::<Vec<_>>()
            ));
        }
        match baseline {
            None => baseline = Some(counts),
            Some(expected) if expected != counts => {
                return Err(format!(
                    "iteration {iteration}: engine counts drifted {expected:?} -> {counts:?}"
                ));
            }
            Some(_) => {}
        }
        drop(engine);
    }
    Ok(format!(
        "{iterations} fresh engines, stable counts {baseline:?}"
    ))
}

fn reset_container_state(engine: &mut Engine, root: qml_runtime::ObjectId) -> Result<(), String> {
    engine
        .set_property(root, "loaded", false)
        .map_err(|error| format!("set loaded=false: {error}"))?;
    engine.flush();
    engine
        .set_property(root, "loaded", true)
        .map_err(|error| format!("set loaded=true: {error}"))?;
    engine.flush();
    engine
        .invoke(root, "clearRows", Vec::new())
        .map_err(|error| format!("clearRows: {error}"))?;
    engine
        .invoke(
            root,
            "appendRow",
            vec![qml_runtime::QmlValue::String("a".into())],
        )
        .map_err(|error| format!("appendRow a: {error}"))?;
    engine
        .invoke(
            root,
            "appendRow",
            vec![qml_runtime::QmlValue::String("b".into())],
        )
        .map_err(|error| format!("appendRow b: {error}"))?;
    engine
        .set_property(root, "count", 3)
        .map_err(|error| format!("set count=3: {error}"))?;
    engine.flush();
    Ok(())
}

fn soak_engine_reload_containers(iterations: usize) -> Result<String, String> {
    let mut engine = Engine::new();
    let mut root = engine
        .load_str(CONTAINER_SOURCE)
        .map_err(|error| format!("initial load: {error}"))?;
    engine
        .set_property(root, "loaded", true)
        .map_err(|error| format!("initial loaded=true: {error}"))?;
    engine
        .set_property(root, "count", 3)
        .map_err(|error| format!("initial count=3: {error}"))?;
    engine.flush();
    let baseline = engine_counts(&engine);
    if baseline.errors > 0 {
        return Err(format!(
            "initial load produced errors: {baseline:?}: {:?}",
            engine
                .diagnostics()
                .iter()
                .filter(|diagnostic| diagnostic.severity == Severity::Error)
                .map(|diagnostic| diagnostic.message.as_str())
                .collect::<Vec<_>>()
        ));
    }

    for iteration in 0..iterations {
        reset_container_state(&mut engine, root)?;
        engine
            .set_property(root, "loaded", false)
            .map_err(|error| format!("iteration {iteration}: toggle off: {error}"))?;
        engine.flush();
        engine
            .set_property(root, "loaded", true)
            .map_err(|error| format!("iteration {iteration}: toggle on: {error}"))?;
        engine.flush();
        engine
            .invoke(root, "reloadLoader", Vec::new())
            .map_err(|error| format!("iteration {iteration}: reloadLoader: {error}"))?;
        engine.flush();
        engine
            .set_property(root, "count", 0)
            .map_err(|error| format!("iteration {iteration}: count=0: {error}"))?;
        engine.flush();
        engine
            .set_property(root, "count", 3)
            .map_err(|error| format!("iteration {iteration}: count=3: {error}"))?;
        engine.flush();
        engine.tick(16.0);
        reset_container_state(&mut engine, root)?;
        let counts = engine_counts(&engine);
        if counts != baseline {
            return Err(format!(
                "iteration {iteration}: container churn drifted {baseline:?} -> {counts:?}"
            ));
        }
    }

    // Reload the whole document in the same engine: destroying the old root
    // must release objects and bindings before the next generation loads.
    for iteration in 0..iterations {
        if !engine.destroy_object(root) {
            return Err(format!("iteration {iteration}: destroy_object returned false"));
        }
        let after_destroy = engine_counts(&engine);
        if after_destroy.objects != 0 || after_destroy.bindings != 0 {
            return Err(format!(
                "iteration {iteration}: objects/bindings survived destroy: {after_destroy:?}"
            ));
        }
        root = engine
            .load_str(CONTAINER_SOURCE)
            .map_err(|error| format!("iteration {iteration}: reload: {error}"))?;
        engine
            .set_property(root, "loaded", true)
            .map_err(|error| format!("iteration {iteration}: reload loaded=true: {error}"))?;
        engine
            .set_property(root, "count", 3)
            .map_err(|error| format!("iteration {iteration}: reload count=3: {error}"))?;
        engine.flush();
        let counts = engine_counts(&engine);
        if counts != baseline {
            return Err(format!(
                "iteration {iteration}: reload counts drifted {baseline:?} -> {counts:?}"
            ));
        }
    }
    Ok(format!(
        "{iterations} container churn + {iterations} document reloads, baseline {baseline:?}"
    ))
}

fn runtime_source_config() -> RuntimeConfig {
    RuntimeConfig::isolated().with_screens(vec![
        Screen::new("DP-1", 1920, 1080, 1.0, true),
        Screen::new("HDMI-A-1", 2560, 1440, 1.5, false),
    ])
}

fn soak_runtime_cycles(iterations: usize) -> Result<String, String> {
    // Fresh Runtime registrations/loads/destroys.
    let mut fixture_baseline: Option<EngineCounts> = None;
    for iteration in 0..iterations {
        let mut runtime = Runtime::with_config(runtime_source_config());
        let root = runtime
            .load_str(RUNTIME_SOURCE)
            .map_err(|error| format!("iteration {iteration}: runtime load: {error}"))?;
        runtime.engine_mut().flush();
        let computed = runtime
            .engine()
            .get_property(root, "computed")
            .map_err(|error| format!("iteration {iteration}: computed: {error}"))?;
        if computed.as_f64() != Some(6.0) {
            return Err(format!("iteration {iteration}: computed = {computed:?}"));
        }
        runtime.engine_mut().tick(10.0);
        let value = runtime
            .engine()
            .get_property(root, "value")
            .map_err(|error| format!("iteration {iteration}: value: {error}"))?;
        if value.as_f64().unwrap_or(0.0) < 3.0 {
            return Err(format!("iteration {iteration}: timer did not advance: {value:?}"));
        }
        if !runtime.process_log().is_empty() || !runtime.exec_log().is_empty() {
            return Err(format!("iteration {iteration}: unexpected process/exec side effects"));
        }
        let counts = engine_counts(runtime.engine());
        if counts.errors > 0 {
            return Err(format!(
                "iteration {iteration}: runtime error diagnostics: {:?}",
                runtime.diagnostics()
            ));
        }
        match fixture_baseline {
            None => fixture_baseline = Some(counts),
            Some(expected) if expected != counts => {
                return Err(format!(
                    "iteration {iteration}: runtime counts drifted {expected:?} -> {counts:?}"
                ));
            }
            Some(_) => {}
        }
    }

    // Same Runtime: load/destroy cycles must return to the singleton baseline.
    let mut runtime = Runtime::with_config(runtime_source_config());
    let base = engine_counts(runtime.engine());
    let mut load_baseline: Option<EngineCounts> = None;
    for iteration in 0..iterations {
        let root = runtime
            .load_str(RUNTIME_SOURCE)
            .map_err(|error| format!("reload iteration {iteration}: {error}"))?;
        runtime.engine_mut().flush();
        let counts = engine_counts(runtime.engine());
        if counts.errors > 0 {
            return Err(format!("reload iteration {iteration}: errors {counts:?}"));
        }
        match load_baseline {
            None => load_baseline = Some(counts),
            Some(expected) if expected != counts => {
                return Err(format!(
                    "reload iteration {iteration}: counts drifted {expected:?} -> {counts:?}"
                ));
            }
            Some(_) => {}
        }
        if !runtime.engine_mut().destroy_object(root) {
            return Err(format!("reload iteration {iteration}: destroy failed"));
        }
        let after = engine_counts(runtime.engine());
        if after != base {
            return Err(format!(
                "reload iteration {iteration}: baseline drifted {base:?} -> {after:?}"
            ));
        }
    }
    Ok(format!(
        "{iterations} fresh runtimes + {iterations} runtime reloads, load baseline {load_baseline:?}"
    ))
}

fn soak_ipc_registry(iterations: usize) -> Result<String, String> {
    let mut registry = IpcRegistry::new();
    for iteration in 0..iterations {
        let handler = IpcHandler::new("soak")
            .with_function("ping", &[], "string", |_| Ok("pong".to_string()))
            .with_function("echo", &["text"], "string", |args| {
                Ok(args.first().cloned().unwrap_or_default())
            })
            .with_property("version", || "0.1.29".to_string());
        registry
            .register(handler)
            .map_err(|error| format!("iteration {iteration}: register: {error}"))?;
        if registry.targets() != vec!["soak"] {
            return Err(format!(
                "iteration {iteration}: unexpected targets {:?}",
                registry.targets()
            ));
        }
        let ping = registry
            .call("soak", "ping", &[])
            .map_err(|error| format!("iteration {iteration}: ping: {error}"))?;
        if ping != "pong" {
            return Err(format!("iteration {iteration}: ping returned {ping:?}"));
        }
        let echo = registry
            .call("soak", "echo", &["value".to_string()])
            .map_err(|error| format!("iteration {iteration}: echo: {error}"))?;
        if echo != "value" {
            return Err(format!("iteration {iteration}: echo returned {echo:?}"));
        }
        let version = registry
            .read_property("soak", "version")
            .map_err(|error| format!("iteration {iteration}: property: {error}"))?;
        if version != "0.1.29" {
            return Err(format!("iteration {iteration}: version = {version:?}"));
        }
        if registry.describe("soak").is_err() {
            return Err(format!("iteration {iteration}: describe failed"));
        }
        if registry.unregister("soak").is_none() {
            return Err(format!("iteration {iteration}: unregister missing"));
        }
        if !registry.targets().is_empty() {
            return Err(format!(
                "iteration {iteration}: targets leaked: {:?}",
                registry.targets()
            ));
        }
    }
    Ok(format!("{iterations} IPC register/call/unregister cycles"))
}

fn soak_session_reload(iterations: usize) -> Result<String, String> {
    let screens = vec![
        ScreenInfo::new("DP-1", 1920, 1080, 1.0).primary(),
        ScreenInfo::new("HDMI-A-1", 2560, 1440, 1.5),
    ];
    let plan = kabuto_plan(&screens, &KabutoConfig::default());
    let mut session = Session::headless();
    session.set_screens(screens);
    session
        .apply_plan(&plan)
        .map_err(|error| format!("initial plan: {error}"))?;
    let baseline_windows = session.windows().count();
    let baseline_surfaces = session.backend().state().surfaces().count();
    let baseline_slots = session.backend().state().pool().slots().count();
    let baseline_in_use = session.backend().state().pool().in_use_count();
    let _ = session.drain_actions();
    if baseline_windows != plan.len() || baseline_surfaces != plan.len() {
        return Err(format!(
            "baseline mismatch: windows={baseline_windows}, surfaces={baseline_surfaces}, plan={}",
            plan.len()
        ));
    }
    for iteration in 0..iterations {
        let mut updated = plan.clone();
        let height = 40 + (iteration as u32 % 7);
        for config in &mut updated.windows {
            if config.role == WindowRole::Bar {
                config.size = Some((config.size.map(|size| size.0).unwrap_or(1920), height));
            }
        }
        session
            .apply_plan(&updated)
            .map_err(|error| format!("iteration {iteration}: apply_plan: {error}"))?;
        let actions = session.drain_actions();
        if actions.iter().any(|action| {
            matches!(
                action,
                kani_wayland::Action::CreateSurface { .. }
                    | kani_wayland::Action::DestroySurface { .. }
            )
        }) {
            return Err(format!(
                "iteration {iteration}: plan reload created/destroyed surfaces"
            ));
        }
        let state = session.backend().state();
        if session.windows().count() != baseline_windows
            || state.surfaces().count() != baseline_surfaces
            || state.pool().slots().count() != baseline_slots
            || state.pool().in_use_count() != baseline_in_use
        {
            return Err(format!(
                "iteration {iteration}: bounded counters drifted windows={} surfaces={} slots={} in_use={}",
                session.windows().count(),
                state.surfaces().count(),
                state.pool().slots().count(),
                state.pool().in_use_count()
            ));
        }
    }

    session
        .apply_plan(&plan)
        .map_err(|error| format!("restore plan: {error}"))?;
    let _ = session.drain_actions();
    session
        .apply_plan(&plan)
        .map_err(|error| format!("re-apply plan: {error}"))?;
    if !session.drain_actions().is_empty() {
        return Err("re-applying identical plan emitted actions".to_string());
    }
    session
        .shutdown()
        .map_err(|error| format!("shutdown: {error}"))?;
    if session.windows().count() != 0 || session.popup_count() != 0 {
        return Err(format!(
            "shutdown left windows={} popups={}",
            session.windows().count(),
            session.popup_count()
        ));
    }
    let stats = session.stats();
    if stats.surfaces_created != stats.surfaces_destroyed {
        return Err(format!(
            "surface accounting leak: created={} destroyed={}",
            stats.surfaces_created, stats.surfaces_destroyed
        ));
    }
    Ok(format!(
        "{iterations} plan reloads, windows={baseline_windows}, slots={baseline_slots}"
    ))
}

fn wm_demo_snapshot() -> ProviderSnapshot {
    let mut first = Windowset::new("1", "one")
        .with_coordinates(vec![0])
        .with_active(true)
        .with_capabilities(true, true, true, true);
    first.projection = Some("proj:a".to_string());
    let mut second = Windowset::new("2", "two")
        .with_coordinates(vec![1])
        .with_capabilities(true, true, true, true);
    second.projection = Some("proj:a".to_string());
    let mut third = Windowset::new("3", "three")
        .with_coordinates(vec![2])
        .with_capabilities(true, true, true, true);
    third.projection = Some("proj:b".to_string());
    ProviderSnapshot {
        screens: vec![
            WmScreen::new("DP-1", 1920, 1080).with_scale(1.0).primary(true),
            WmScreen::new("HDMI-A-1", 2560, 1440).with_scale(1.5),
        ],
        projections: vec![
            WindowsetProjection::new("proj:a", vec!["DP-1".to_string()]),
            WindowsetProjection::new("proj:b", vec!["HDMI-A-1".to_string()]),
        ],
        windowsets: vec![first, second, third],
        windows: vec![
            Toplevel::new("w1", "Window One")
                .with_workspace("1")
                .with_geometry(10, 20, 800, 600),
            Toplevel::new("w2", "Window Two")
                .with_workspace("3")
                .with_geometry(0, 0, 640, 480),
        ],
        focus: FocusState {
            focused_screen: None,
            focused_workspace: Some("1".to_string()),
            focused_window: Some("w1".to_string()),
        },
    }
}

fn soak_wm_updates(iterations: usize) -> Result<String, String> {
    let mut service = WindowManagerService::with_provider(Box::new(StaticProvider::new(
        wm_demo_snapshot(),
    )));
    let events = Rc::new(RefCell::new(0usize));
    let counter = events.clone();
    let listener = service.subscribe(move |_| *counter.borrow_mut() += 1);
    let baseline_windowsets = service.windowsets().len();
    let baseline_windows = service.windows().len();
    let baseline_projections = service.projections().len();
    let baseline_screens = service.screens().len();

    for iteration in 0..iterations {
        let active = iteration % 2 == 0;
        service
            .apply_provider_event(ProviderEvent::WorkspaceActive {
                id: "2".to_string(),
                active,
            })
            .map_err(|error| format!("iteration {iteration}: active: {error}"))?;
        service
            .apply_provider_event(ProviderEvent::WorkspaceName {
                id: "2".to_string(),
                name: format!("ws-{iteration}"),
            })
            .map_err(|error| format!("iteration {iteration}: rename: {error}"))?;
        let mut window = service
            .window("w1")
            .cloned()
            .ok_or_else(|| format!("iteration {iteration}: missing w1"))?;
        window.title = format!("Window {iteration}");
        window.x = (iteration as i32) % 64;
        service
            .apply_provider_event(ProviderEvent::WindowUpsert { window })
            .map_err(|error| format!("iteration {iteration}: window upsert: {error}"))?;
        service
            .apply_provider_event(ProviderEvent::FocusChanged {
                focus: FocusState {
                    focused_screen: None,
                    focused_workspace: Some(if active { "1" } else { "2" }.to_string()),
                    focused_window: Some("w1".to_string()),
                },
            })
            .map_err(|error| format!("iteration {iteration}: focus: {error}"))?;

        let temp = Windowset::new(format!("tmp-{iteration}"), "temp")
            .with_coordinates(vec![else_coordinate(iteration)])
            .with_projection("proj:a");
        service
            .apply_provider_event(ProviderEvent::WorkspaceUpsert { workspace: temp })
            .map_err(|error| format!("iteration {iteration}: temp upsert: {error}"))?;
        service
            .apply_provider_event(ProviderEvent::WorkspaceRemove {
                id: format!("tmp-{iteration}"),
            })
            .map_err(|error| format!("iteration {iteration}: temp remove: {error}"))?;

        if service.windowsets().len() != baseline_windowsets
            || service.windows().len() != baseline_windows
            || service.projections().len() != baseline_projections
            || service.screens().len() != baseline_screens
            || service.layout(kani_wm::LayoutAxis::Horizontal).is_none()
            || service.layout(kani_wm::LayoutAxis::Vertical).is_none()
            || service.degraded().is_some()
        {
            return Err(format!(
                "iteration {iteration}: WM state drifted windowsets={} windows={} projections={} screens={}",
                service.windowsets().len(),
                service.windows().len(),
                service.projections().len(),
                service.screens().len()
            ));
        }
    }
    let event_count = *events.borrow();
    if event_count == 0 {
        return Err("WM listener received no events".to_string());
    }
    if !service.unsubscribe(listener) || service.unsubscribe(listener) {
        return Err("WM listener unsubscribe accounting mismatch".to_string());
    }
    for _ in 0..iterations.min(64) {
        let id = service.subscribe(|_| {});
        if !service.unsubscribe(id) {
            return Err("WM subscribe/unsubscribe churn failed".to_string());
        }
    }
    Ok(format!(
        "{iterations} state-update batches, {event_count} listener events, bounded collections"
    ))
}

fn else_coordinate(iteration: usize) -> i32 {
    (iteration as i32 % 4) + 4
}

fn real_fixture_paths() -> Vec<(String, PathBuf)> {
    let mut fixtures = Vec::new();
    let kani = kani_root();
    for relative in [
        "tests/fixtures/Good.qml",
        "tests/fixtures/animationframe.qml",
    ] {
        let path = kani.join(relative);
        if path.is_file() {
            fixtures.push((format!("kani/{relative}"), path));
        }
    }
    if let CorpusRoot::Found(root) = locate_kabuto_root() {
        for relative in ["theme/ShellLayout.qml", "theme/SpectrumFeed.qml"] {
            let path = root.join(relative);
            if path.is_file() {
                fixtures.push((format!("kabuto/{relative}"), path));
            }
        }
    }
    fixtures
}

fn soak_real_fixtures(iterations: usize) -> Result<String, String> {
    let fixtures = real_fixture_paths();
    if fixtures.is_empty() {
        return Err("no real Kani/Kabuto fixtures found".to_string());
    }
    let mut summaries = Vec::new();
    for (label, path) in &fixtures {
        let mut baseline: Option<(String, usize, usize, usize)> = None;
        for iteration in 0..iterations {
            let mut engine = Engine::with_config(EngineConfig {
                strict: false,
                ..EngineConfig::default()
            });
            let root = engine
                .load_file(path)
                .map_err(|error| format!("{label} iteration {iteration}: {error}"))?;
            engine.flush();
            let summary = (
                engine.type_name(root).unwrap_or_default().to_string(),
                engine.object_ids().len(),
                engine.bindings().len(),
                engine.diagnostics().len(),
            );
            match baseline {
                None => baseline = Some(summary),
                Some(expected) if expected != summary => {
                    return Err(format!(
                        "{label} iteration {iteration}: drifted {expected:?} -> {summary:?}"
                    ));
                }
                Some(_) => {}
            }
        }
        summaries.push(format!(
            "{label}: {:?}",
            baseline.unwrap_or_else(|| ("missing".to_string(), 0, 0, 0))
        ));
    }
    Ok(format!(
        "{iterations} iteration(s) each over {} fixture(s): {}",
        fixtures.len(),
        summaries.join("; ")
    ))
}

fn soak_rss_check(before: Option<u64>, after: Option<u64>) -> Result<String, String> {
    match (before, after) {
        (Some(before), Some(after)) => {
            let allowance = rss_growth_allowance_kb(before);
            let growth = after.saturating_sub(before);
            if growth > allowance {
                return Err(format!(
                    "RSS grew {growth} kB (before {before}, after {after}, allowance {allowance})"
                ));
            }
            Ok(format!(
                "RSS {before} -> {after} kB (growth {growth} kB, allowance {allowance} kB)"
            ))
        }
        _ => Err("RSS unavailable".to_string()),
    }
}

fn push_result(
    report: &mut ConformanceReport,
    id: &str,
    result: Result<String, String>,
) {
    match result {
        Ok(detail) => report.push(ConformanceCheck::pass(id, detail)),
        Err(detail) => report.push(ConformanceCheck::fail(id, detail)),
    }
}

/// Run the deterministic soak suite using `config`.
pub fn run_soak(config: &SoakConfig) -> SoakOutcome {
    let iterations = config.iterations.max(1);
    let fixtures = config.real_fixture_iterations.max(1);

    // Warm up allocations before the RSS baseline.
    let _ = soak_engine_cycle(2);
    let rss_before_kb = read_self_rss_kb();

    let mut report = ConformanceReport::new("Kani headless soak");
    push_result(&mut report, "engine-cycle", soak_engine_cycle(iterations));
    push_result(
        &mut report,
        "engine-reload-containers",
        soak_engine_reload_containers(iterations),
    );
    push_result(&mut report, "runtime-cycles", soak_runtime_cycles(iterations));
    push_result(&mut report, "ipc-registry", soak_ipc_registry(iterations));
    push_result(
        &mut report,
        "session-reload",
        soak_session_reload(iterations),
    );
    push_result(&mut report, "wm-updates", soak_wm_updates(iterations));
    push_result(
        &mut report,
        "real-fixtures",
        soak_real_fixtures(fixtures),
    );

    let rss_after_kb = read_self_rss_kb();
    match soak_rss_check(rss_before_kb, rss_after_kb) {
        Ok(detail) => report.push(ConformanceCheck::pass("rss", detail)),
        Err(detail) => {
            if rss_before_kb.is_none() || rss_after_kb.is_none() {
                report.push(ConformanceCheck::skip("rss", detail));
            } else {
                report.push(ConformanceCheck::fail("rss", detail));
            }
        }
    }

    let mut notes = vec![
        "deterministic iteration-based soak (no wall-clock assertions)".to_string(),
        format!("iterations: {iterations}, real fixture iterations: {fixtures}"),
    ];
    if let (Some(before), Some(after)) = (rss_before_kb, rss_after_kb) {
        notes.push(format!(
            "RSS {before} kB -> {after} kB (allowance +{} kB)",
            rss_growth_allowance_kb(before)
        ));
    }
    report.soak = Some(SoakReport {
        duration_seconds: 0,
        sample_interval_seconds: 0,
        iterations: iterations as u64,
        warmup_iterations: 2,
        metrics: None,
        notes,
    });

    SoakOutcome {
        config: SoakConfig {
            iterations,
            real_fixture_iterations: fixtures,
        },
        report,
        rss_before_kb,
        rss_after_kb,
    }
}
