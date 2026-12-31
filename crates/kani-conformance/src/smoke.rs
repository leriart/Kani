//! Headless smoke helpers for loading real QML with `qml-runtime`.
//!
//! Loading is always done in lenient mode so documents that reference
//! Quickshell services or desktop-only types outside the headless subset still
//! produce an object tree and diagnostics instead of failing hard.

use std::path::Path;

use qml_runtime::{Diagnostic, Engine, LoadError, ObjectId, Severity};

/// Summary of one headless document load.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SmokeSummary {
    pub root: ObjectId,
    pub root_type: String,
    pub object_count: usize,
    pub diagnostics: usize,
    pub errors: usize,
}

/// Load a QML file with a lenient engine and return the engine plus the root.
pub fn load_lenient_file(path: &Path) -> Result<(Engine, ObjectId), LoadError> {
    let mut engine = Engine::new_lenient();
    let root = engine.load_file(path)?;
    Ok((engine, root))
}

/// Load QML source with a lenient engine and return the engine plus the root.
pub fn load_lenient_str(source: &str) -> Result<(Engine, ObjectId), LoadError> {
    let mut engine = Engine::new_lenient();
    let root = engine.load_str(source)?;
    Ok((engine, root))
}

/// Build a summary from an already loaded engine.
pub fn summarize(engine: &Engine, root: ObjectId) -> SmokeSummary {
    let diagnostics = engine.diagnostics();
    SmokeSummary {
        root,
        root_type: engine.type_name(root).unwrap_or_default().to_string(),
        object_count: engine.object_ids().len(),
        diagnostics: diagnostics.len(),
        errors: count_errors(diagnostics),
    }
}

pub fn count_errors(diagnostics: &[Diagnostic]) -> usize {
    diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.severity == Severity::Error)
        .count()
}

/// Message list for deterministic diagnostics assertions/logging.
pub fn diagnostic_messages(engine: &Engine) -> Vec<String> {
    engine
        .diagnostics()
        .iter()
        .map(|diagnostic| diagnostic.message.clone())
        .collect()
}
