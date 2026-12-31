// SPDX-License-Identifier: AGPL-3.0-only
//! Deterministic startup/parse/load regressions.
//!
//! This branch has no persistent `qml-runtime` compilation cache or async
//! `Loader` time-slicing API yet, so startup coverage uses fixed iteration
//! counts instead of wall-clock timings: parsing and headless loading must
//! produce identical ASTs, object/binding counts and diagnostics on every
//! iteration.

use std::path::Path;

use qml_runtime::{Engine, Severity};
use qml_syntax::Document;
use serde::{Deserialize, Serialize};

/// Stable counters captured from one parse+load iteration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StartupSample {
    pub root_type: String,
    pub object_count: usize,
    pub binding_count: usize,
    pub diagnostics: usize,
    pub errors: usize,
}

/// Result of repeating parse+load for a fixed iteration count.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeterminismReport {
    pub iterations: usize,
    pub parse_stable: bool,
    pub load_stable: bool,
    pub sample: StartupSample,
}

fn load_sample(path: &Path) -> Result<StartupSample, String> {
    let mut engine = Engine::new_lenient();
    let root = engine
        .load_file(path)
        .map_err(|error| format!("load {}: {error}", path.display()))?;
    engine.flush();
    let diagnostics = engine.diagnostics();
    let errors = diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity == Severity::Error)
        .count();
    Ok(StartupSample {
        root_type: engine.type_name(root).unwrap_or_default().to_string(),
        object_count: engine.object_ids().len(),
        binding_count: engine.bindings().len(),
        diagnostics: diagnostics.len(),
        errors,
    })
}

fn parse_document(path: &Path) -> Result<Document, String> {
    qml_syntax::parse_file(path).map_err(|error| format!("parse {}: {error}", path.display()))
}

/// Parse and headlessly load `path` `iterations` times and compare results.
///
/// No wall-clock measurement is performed, so test results do not depend on
/// host speed or scheduler noise.
pub fn check_file_determinism(
    path: &Path,
    iterations: usize,
) -> Result<DeterminismReport, String> {
    let iterations = iterations.max(1);
    let baseline_document = parse_document(path)?;
    let baseline_sample = load_sample(path)?;
    let mut parse_stable = true;
    let mut load_stable = true;
    for _ in 1..iterations {
        let document = parse_document(path)?;
        if document != baseline_document {
            parse_stable = false;
        }
        let sample = load_sample(path)?;
        if sample != baseline_sample {
            load_stable = false;
        }
    }
    Ok(DeterminismReport {
        iterations,
        parse_stable,
        load_stable,
        sample: baseline_sample,
    })
}

/// Same as [`check_file_determinism`] for an in-memory QML source string.
pub fn check_str_determinism(
    source: &str,
    iterations: usize,
) -> Result<DeterminismReport, String> {
    let iterations = iterations.max(1);
    let baseline_document =
        qml_syntax::parse_str(source).map_err(|error| format!("parse source: {error}"))?;
    let baseline_sample = {
        let mut engine = Engine::new_lenient();
        let root = engine
            .load_str(source)
            .map_err(|error| format!("load source: {error}"))?;
        engine.flush();
        let diagnostics = engine.diagnostics();
        StartupSample {
            root_type: engine.type_name(root).unwrap_or_default().to_string(),
            object_count: engine.object_ids().len(),
            binding_count: engine.bindings().len(),
            diagnostics: diagnostics.len(),
            errors: diagnostics
                .iter()
                .filter(|diagnostic| diagnostic.severity == Severity::Error)
                .count(),
        }
    };
    let mut parse_stable = true;
    let mut load_stable = true;
    for _ in 1..iterations {
        let document =
            qml_syntax::parse_str(source).map_err(|error| format!("parse source: {error}"))?;
        if document != baseline_document {
            parse_stable = false;
        }
        let mut engine = Engine::new_lenient();
        let root = engine
            .load_str(source)
            .map_err(|error| format!("load source: {error}"))?;
        engine.flush();
        let diagnostics = engine.diagnostics();
        let sample = StartupSample {
            root_type: engine.type_name(root).unwrap_or_default().to_string(),
            object_count: engine.object_ids().len(),
            binding_count: engine.bindings().len(),
            diagnostics: diagnostics.len(),
            errors: diagnostics
                .iter()
                .filter(|diagnostic| diagnostic.severity == Severity::Error)
                .count(),
        };
        if sample != baseline_sample {
            load_stable = false;
        }
    }
    Ok(DeterminismReport {
        iterations,
        parse_stable,
        load_stable,
        sample: baseline_sample,
    })
}
