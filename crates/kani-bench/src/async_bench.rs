// SPDX-License-Identifier: AGPL-3.0-only
//! Async Loader time-slicing benchmark: per-tick work and deterministic counts.

use std::time::Instant;

use qml_runtime::{Engine, EngineConfig, ObjectId};
use serde::{Deserialize, Serialize};

use crate::env::median;

/// One async or synchronous loader workload case.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AsyncCase {
    pub kind: String,
    pub budget: usize,
    pub ticks: usize,
    pub pauses: usize,
    pub total_objects: usize,
    pub loader_objects: usize,
    pub max_objects_per_tick: usize,
    pub avg_objects_per_tick: f64,
    pub per_tick_objects: Vec<usize>,
    pub runs_ms: Vec<f64>,
    pub elapsed_ms_median: f64,
    pub final_ready: bool,
    pub progress_at_end: f64,
}

/// Budget-zero pause followed by resume with a valid budget.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AsyncPauseResume {
    pub budget_after_resume: usize,
    pub paused_ticks: usize,
    pub objects_while_paused: usize,
    pub progress_while_paused: f64,
    pub resumed_ticks: usize,
    pub final_ready: bool,
    pub paused_ms_median: f64,
    pub resumed_ms_median: f64,
}

/// Async Loader benchmark result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AsyncSection {
    pub workload_children: usize,
    pub cases: Vec<AsyncCase>,
    pub pause_resume: AsyncPauseResume,
}

fn loader_source(children: usize, asynchronous: bool) -> String {
    let mut source = String::from(
        "import QtQuick\nQtObject {\n    id: root\n    Loader {\n        id: loader\n",
    );
    source.push_str(&format!("        asynchronous: {asynchronous}\n"));
    source.push_str("        sourceComponent: Component {\n            Item {\n");
    source.push_str("                property int rootValue: 1\n");
    for index in 0..children {
        source.push_str(&format!(
            "                Item {{ property int idx: {index} }}\n"
        ));
    }
    source.push_str("            }\n        }\n    }\n}\n");
    source
}

fn find_loader(engine: &Engine) -> Option<ObjectId> {
    engine.object_ids().into_iter().find(|id| {
        engine
            .object(*id)
            .and_then(|object| object.id_name.as_deref())
            == Some("loader")
    })
}

fn loader_status(engine: &Engine, loader: ObjectId) -> f64 {
    engine
        .get_property(loader, "status")
        .ok()
        .and_then(|value| value.as_f64())
        .unwrap_or(0.0)
}

fn loader_progress(engine: &Engine, loader: ObjectId) -> f64 {
    engine
        .get_property(loader, "progress")
        .ok()
        .and_then(|value| value.as_f64())
        .unwrap_or(0.0)
}

fn loader_item_objects(engine: &Engine, loader: ObjectId) -> usize {
    let item = engine
        .get_property(loader, "item")
        .ok()
        .and_then(|value| value.as_object());
    match item {
        Some(item) => 1 + engine.children(item).len(),
        None => 0,
    }
}

struct AsyncRun {
    ticks: usize,
    pauses: usize,
    total_objects: usize,
    loader_objects: usize,
    max_objects_per_tick: usize,
    avg_objects_per_tick: f64,
    per_tick_objects: Vec<usize>,
    final_ready: bool,
    progress_at_end: f64,
}

fn run_async_once(children: usize, budget: usize) -> Result<AsyncRun, String> {
    let mut engine = Engine::with_config(EngineConfig {
        strict: true,
        async_budget: 0,
        ..EngineConfig::default()
    });
    engine
        .load_str(&loader_source(children, true))
        .map_err(|e| format!("load async source: {e}"))?;
    let loader = find_loader(&engine).ok_or_else(|| "loader id not found".to_string())?;
    engine.set_async_budget(budget);
    let max_ticks = (children * 4 + 256).max(1024);
    let mut ticks = 0usize;
    let mut pauses = 0usize;
    let mut per_tick_objects = Vec::new();
    let mut previous_objects = engine.object_ids().len();
    while loader_status(&engine, loader) != 1.0 && ticks < max_ticks {
        let previous_progress = loader_progress(&engine, loader);
        let pending_before = engine.pending_async_jobs();
        engine.tick(16.0);
        ticks += 1;
        let now_objects = engine.object_ids().len();
        let delta = now_objects.saturating_sub(previous_objects);
        previous_objects = now_objects;
        per_tick_objects.push(delta);
        let progress = loader_progress(&engine, loader);
        let made_work = delta > 0 || (progress - previous_progress).abs() > 1e-9;
        if pending_before > 0 && !made_work && loader_status(&engine, loader) != 1.0 {
            pauses += 1;
        }
    }
    let final_ready = loader_status(&engine, loader) == 1.0;
    let progress_at_end = loader_progress(&engine, loader);
    let total_objects = engine.object_ids().len();
    let loader_objects = loader_item_objects(&engine, loader);
    let max_objects_per_tick = per_tick_objects.iter().copied().max().unwrap_or(0);
    let sum: usize = per_tick_objects.iter().sum();
    let avg_objects_per_tick = if ticks > 0 {
        sum as f64 / ticks as f64
    } else {
        0.0
    };
    Ok(AsyncRun {
        ticks,
        pauses,
        total_objects,
        loader_objects,
        max_objects_per_tick,
        avg_objects_per_tick,
        per_tick_objects,
        final_ready,
        progress_at_end,
    })
}

fn run_sync_once(children: usize) -> Result<(f64, AsyncRun), String> {
    let mut engine = Engine::with_config(EngineConfig {
        strict: true,
        async_budget: 0,
        ..EngineConfig::default()
    });
    let started = Instant::now();
    engine
        .load_str(&loader_source(children, false))
        .map_err(|e| format!("load sync source: {e}"))?;
    let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
    let loader = find_loader(&engine).ok_or_else(|| "loader id not found".to_string())?;
    let final_ready = loader_status(&engine, loader) == 1.0;
    let progress_at_end = loader_progress(&engine, loader);
    let total_objects = engine.object_ids().len();
    let loader_objects = loader_item_objects(&engine, loader);
    let run = AsyncRun {
        ticks: 0,
        pauses: 0,
        total_objects,
        loader_objects,
        max_objects_per_tick: loader_objects,
        avg_objects_per_tick: 0.0,
        per_tick_objects: vec![loader_objects],
        final_ready,
        progress_at_end,
    };
    Ok((elapsed_ms, run))
}

fn measure_async_case(children: usize, budget: usize, runs: usize) -> Result<AsyncCase, String> {
    let runs = runs.max(1);
    let mut times = Vec::with_capacity(runs);
    let mut last: Option<AsyncRun> = None;
    for _ in 0..runs {
        let started = Instant::now();
        let run = run_async_once(children, budget)?;
        times.push(started.elapsed().as_secs_f64() * 1000.0);
        last = Some(run);
    }
    let run = last.expect("runs >= 1");
    Ok(AsyncCase {
        kind: "async".to_string(),
        budget,
        ticks: run.ticks,
        pauses: run.pauses,
        total_objects: run.total_objects,
        loader_objects: run.loader_objects,
        max_objects_per_tick: run.max_objects_per_tick,
        avg_objects_per_tick: run.avg_objects_per_tick,
        per_tick_objects: run.per_tick_objects,
        runs_ms: times.clone(),
        elapsed_ms_median: median(&times),
        final_ready: run.final_ready,
        progress_at_end: run.progress_at_end,
    })
}

fn measure_sync_case(children: usize, runs: usize) -> Result<AsyncCase, String> {
    let runs = runs.max(1);
    let mut times = Vec::with_capacity(runs);
    let mut last: Option<AsyncRun> = None;
    for _ in 0..runs {
        let (elapsed, run) = run_sync_once(children)?;
        times.push(elapsed);
        last = Some(run);
    }
    let run = last.expect("runs >= 1");
    Ok(AsyncCase {
        kind: "sync".to_string(),
        budget: 0,
        ticks: run.ticks,
        pauses: run.pauses,
        total_objects: run.total_objects,
        loader_objects: run.loader_objects,
        max_objects_per_tick: run.max_objects_per_tick,
        avg_objects_per_tick: 0.0,
        per_tick_objects: run.per_tick_objects,
        runs_ms: times.clone(),
        elapsed_ms_median: median(&times),
        final_ready: run.final_ready,
        progress_at_end: run.progress_at_end,
    })
}

fn run_pause_resume_once(
    children: usize,
    pause_ticks: usize,
    resume_budget: usize,
) -> Result<(f64, f64, AsyncPauseResume), String> {
    let mut engine = Engine::with_config(EngineConfig {
        strict: true,
        async_budget: 0,
        ..EngineConfig::default()
    });
    engine
        .load_str(&loader_source(children, true))
        .map_err(|e| format!("load pause source: {e}"))?;
    let loader = find_loader(&engine).ok_or_else(|| "loader id not found".to_string())?;
    let start_objects = engine.object_ids().len();
    let start_progress = loader_progress(&engine, loader);

    let paused_start = Instant::now();
    for _ in 0..pause_ticks {
        engine.tick(16.0);
    }
    let paused_ms = paused_start.elapsed().as_secs_f64() * 1000.0;
    let objects_while_paused = engine.object_ids().len().saturating_sub(start_objects);
    let progress_while_paused = loader_progress(&engine, loader);
    let _ = start_progress;

    engine.set_async_budget(resume_budget);
    let resumed_start = Instant::now();
    let mut resumed_ticks = 0usize;
    let max_ticks = (children * 4 + 256).max(1024);
    while loader_status(&engine, loader) != 1.0 && resumed_ticks < max_ticks {
        engine.tick(16.0);
        resumed_ticks += 1;
    }
    let resumed_ms = resumed_start.elapsed().as_secs_f64() * 1000.0;
    let result = AsyncPauseResume {
        budget_after_resume: resume_budget,
        paused_ticks: pause_ticks,
        objects_while_paused,
        progress_while_paused,
        resumed_ticks,
        final_ready: loader_status(&engine, loader) == 1.0,
        paused_ms_median: paused_ms,
        resumed_ms_median: resumed_ms,
    };
    Ok((paused_ms, resumed_ms, result))
}

/// Benchmark time-sliced Loader budgets against synchronous loading.
pub fn run_async(
    children: usize,
    budgets: &[usize],
    runs: usize,
) -> Result<AsyncSection, String> {
    let mut cases = Vec::new();
    for &budget in budgets {
        if budget == 0 {
            continue;
        }
        cases.push(measure_async_case(children, budget, runs)?);
    }
    cases.push(measure_sync_case(children, runs)?);

    let take_runs = runs.max(1);
    let mut paused_times = Vec::with_capacity(take_runs);
    let mut resumed_times = Vec::with_capacity(take_runs);
    let mut last_resume: Option<AsyncPauseResume> = None;
    let resume_budget = budgets
        .iter()
        .copied()
        .filter(|b| *b > 0)
        .min()
        .unwrap_or(8)
        .max(1);
    let pause_ticks = 4usize;
    for _ in 0..take_runs {
        let (paused, resumed, result) = run_pause_resume_once(children, pause_ticks, resume_budget)?;
        paused_times.push(paused);
        resumed_times.push(resumed);
        last_resume = Some(result);
    }
    let mut pause_resume = last_resume.expect("runs >= 1");
    pause_resume.paused_ms_median = median(&paused_times);
    pause_resume.resumed_ms_median = median(&resumed_times);

    Ok(AsyncSection {
        workload_children: children,
        cases,
        pause_resume,
    })
}
