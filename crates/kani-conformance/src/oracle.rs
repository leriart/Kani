//! Differential-oracle harness skeleton (Qt oracle vs Rust runtime).
//!
//! A Qt reference runner lives outside this crate and must emit the same
//! [`OracleSnapshot`] JSON format. This module has no Qt dependency: it defines
//! the case/snapshot schema, a [`RuntimeOracle`] trait, a Rust implementation
//! backed by `qml-runtime`, and a tolerant diff helper.

use std::collections::BTreeMap;
use std::fmt;

use qml_runtime::{Engine, ObjectId, QmlValue};
use serde::{Deserialize, Serialize};

use crate::smoke::load_lenient_str;

/// Version of the oracle snapshot schema.
pub const ORACLE_SCHEMA_VERSION: u32 = 1;

/// Input case for a differential run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OracleCase {
    pub id: String,
    pub source: String,
}

impl OracleCase {
    pub fn new(id: impl Into<String>, source: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            source: source.into(),
        }
    }
}

/// Opaque-ish value representation that stays JSON-friendly and deterministic.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum OracleValue {
    Undefined,
    Null,
    Bool(bool),
    Number(f64),
    NonFinite(String),
    String(String),
    Array(Vec<OracleValue>),
    Map(BTreeMap<String, OracleValue>),
    Object,
    Function,
}

impl From<&QmlValue> for OracleValue {
    fn from(value: &QmlValue) -> Self {
        match value {
            QmlValue::Undefined => Self::Undefined,
            QmlValue::Null => Self::Null,
            QmlValue::Bool(value) => Self::Bool(*value),
            QmlValue::Number(number) if number.is_finite() => Self::Number(*number),
            QmlValue::Number(number) => Self::NonFinite(number.to_string()),
            QmlValue::String(value) => Self::String(value.clone()),
            QmlValue::Array(items) => Self::Array(items.iter().map(Self::from).collect()),
            QmlValue::Map(map) => Self::Map(
                map.iter()
                    .map(|(key, value)| (key.clone(), Self::from(value)))
                    .collect(),
            ),
            QmlValue::Object(_) => Self::Object,
            QmlValue::Function(_) => Self::Function,
        }
    }
}

/// One diagnostic in a snapshot (line/object ids are runtime-specific and
/// deliberately omitted from the canonical form).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OracleDiagnostic {
    pub severity: String,
    pub message: String,
}

/// Canonical snapshot produced by both the Qt oracle and the Rust runtime.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct OracleSnapshot {
    pub schema_version: u32,
    pub case_id: String,
    pub root_type: Option<String>,
    pub root_properties: BTreeMap<String, OracleValue>,
    pub root_functions: Vec<String>,
    pub object_types: BTreeMap<String, usize>,
    pub object_count: usize,
    pub diagnostics: Vec<OracleDiagnostic>,
}

/// Obstacle-free trait implemented by any oracle backend.
pub trait RuntimeOracle {
    type Error: fmt::Display;

    fn run(&mut self, case: &OracleCase) -> Result<OracleSnapshot, Self::Error>;
}

/// Rust-side oracle backed by `qml-runtime` in lenient mode.
#[derive(Debug, Clone, Default)]
pub struct RustRuntimeOracle;

impl RustRuntimeOracle {
    pub fn new() -> Self {
        Self
    }
}

impl RuntimeOracle for RustRuntimeOracle {
    type Error = String;

    fn run(&mut self, case: &OracleCase) -> Result<OracleSnapshot, Self::Error> {
        let (engine, root) = load_lenient_str(&case.source).map_err(|error| error.to_string())?;
        Ok(snapshot_from_engine(&engine, &case.id, root))
    }
}

/// Build a canonical snapshot from a loaded lenient engine.
pub fn snapshot_from_engine(engine: &Engine, case_id: &str, root: ObjectId) -> OracleSnapshot {
    let root_type = engine.type_name(root).map(str::to_string);

    let mut root_properties = BTreeMap::new();
    let mut root_functions = Vec::new();
    if let Some(object) = engine.object(root) {
        for property in &object.properties {
            root_properties.insert(property.name.clone(), OracleValue::from(&property.value));
        }
        for (name, value) in &object.dynamic_properties {
            root_properties.insert(name.clone(), OracleValue::from(value));
        }
        root_functions.extend(object.functions.keys().cloned());
        root_functions.sort();
    }

    let mut object_types = BTreeMap::new();
    let ids = engine.object_ids();
    for id in &ids {
        if let Some(name) = engine.type_name(*id) {
            *object_types.entry(name.to_string()).or_insert(0) += 1;
        }
    }

    let diagnostics = engine
        .diagnostics()
        .iter()
        .map(|diagnostic| OracleDiagnostic {
            severity: format!("{:?}", diagnostic.severity).to_lowercase(),
            message: diagnostic.message.clone(),
        })
        .collect();

    OracleSnapshot {
        schema_version: ORACLE_SCHEMA_VERSION,
        case_id: case_id.to_string(),
        root_type,
        root_properties,
        root_functions,
        object_types,
        object_count: ids.len(),
        diagnostics,
    }
}

/// How strict a differential comparison should be.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OracleDiffConfig {
    /// Optional subset of root properties to compare. `None` compares every
    /// property present in either snapshot.
    pub properties: Option<Vec<String>>,
    /// Ignore diagnostics whose message contains any of these substrings
    /// (for example missing desktop services known to be absent headless).
    pub ignore_diagnostics_containing: Vec<String>,
    /// Extra properties reported by the implementation under test are ignored
    /// (Qt built-ins and dynamic lenient properties often differ).
    pub ignore_extra_properties: bool,
}

impl Default for OracleDiffConfig {
    fn default() -> Self {
        Self {
            properties: None,
            ignore_diagnostics_containing: Vec::new(),
            ignore_extra_properties: true,
        }
    }
}

/// Kind of a single difference between reference and implementation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DifferenceKind {
    RootType,
    PropertyMissing,
    PropertyValue,
    PropertyExtra,
    FunctionMissing,
    FunctionExtra,
    ObjectCount,
    DiagnosticMissing,
    DiagnosticExtra,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OracleDifference {
    pub kind: DifferenceKind,
    pub path: String,
    pub expected: Option<String>,
    pub actual: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OracleDiff {
    pub case_id: String,
    pub differences: Vec<OracleDifference>,
}

impl OracleDiff {
    pub fn matched(&self) -> bool {
        self.differences.is_empty()
    }
}

/// Compare a reference snapshot (`expected`, e.g. Qt oracle) with the snapshot
/// from the implementation under test (`actual`, e.g. Rust runtime).
pub fn compare_snapshots(
    expected: &OracleSnapshot,
    actual: &OracleSnapshot,
    config: &OracleDiffConfig,
) -> OracleDiff {
    let mut differences = Vec::new();

    if expected.root_type != actual.root_type {
        differences.push(OracleDifference {
            kind: DifferenceKind::RootType,
            path: "root.type".to_string(),
            expected: expected.root_type.clone(),
            actual: actual.root_type.clone(),
        });
    }

    let property_names: Vec<&String> = match &config.properties {
        Some(list) => list.iter().collect(),
        None => {
            let mut keys: Vec<&String> = expected
                .root_properties
                .keys()
                .chain(actual.root_properties.keys())
                .collect();
            keys.sort();
            keys.dedup();
            keys
        }
    };

    for name in property_names {
        let path = format!("root.properties.{name}");
        match (
            expected.root_properties.get(name),
            actual.root_properties.get(name),
        ) {
            (Some(want), Some(got)) => {
                if want != got {
                    differences.push(OracleDifference {
                        kind: DifferenceKind::PropertyValue,
                        path,
                        expected: Some(format_value(want)),
                        actual: Some(format_value(got)),
                    });
                }
            }
            (Some(want), None) => differences.push(OracleDifference {
                kind: DifferenceKind::PropertyMissing,
                path,
                expected: Some(format_value(want)),
                actual: None,
            }),
            (None, Some(got)) => {
                if !config.ignore_extra_properties {
                    differences.push(OracleDifference {
                        kind: DifferenceKind::PropertyExtra,
                        path,
                        expected: None,
                        actual: Some(format_value(got)),
                    });
                }
            }
            (None, None) => {}
        }
    }

    for function in &expected.root_functions {
        if !actual.root_functions.contains(function) {
            differences.push(OracleDifference {
                kind: DifferenceKind::FunctionMissing,
                path: format!("root.functions.{function}"),
                expected: Some(function.clone()),
                actual: None,
            });
        }
    }
    for function in &actual.root_functions {
        if !expected.root_functions.contains(function) {
            differences.push(OracleDifference {
                kind: DifferenceKind::FunctionExtra,
                path: format!("root.functions.{function}"),
                expected: None,
                actual: Some(function.clone()),
            });
        }
    }

    if expected.object_count != actual.object_count {
        differences.push(OracleDifference {
            kind: DifferenceKind::ObjectCount,
            path: "object_count".to_string(),
            expected: Some(expected.object_count.to_string()),
            actual: Some(actual.object_count.to_string()),
        });
    }

    let expected_diags = filtered_diagnostics(expected, config);
    let actual_diags = filtered_diagnostics(actual, config);
    for diagnostic in &expected_diags {
        if !actual_diags.contains(diagnostic) {
            differences.push(OracleDifference {
                kind: DifferenceKind::DiagnosticMissing,
                path: "diagnostics".to_string(),
                expected: Some(diagnostic.message.clone()),
                actual: None,
            });
        }
    }
    for diagnostic in &actual_diags {
        if !expected_diags.contains(diagnostic) {
            differences.push(OracleDifference {
                kind: DifferenceKind::DiagnosticExtra,
                path: "diagnostics".to_string(),
                expected: None,
                actual: Some(diagnostic.message.clone()),
            });
        }
    }

    OracleDiff {
        case_id: expected.case_id.clone(),
        differences,
    }
}

fn filtered_diagnostics(
    snapshot: &OracleSnapshot,
    config: &OracleDiffConfig,
) -> Vec<OracleDiagnostic> {
    snapshot
        .diagnostics
        .iter()
        .filter(|diagnostic| {
            !config
                .ignore_diagnostics_containing
                .iter()
                .any(|needle| diagnostic.message.contains(needle))
        })
        .cloned()
        .collect()
}

fn format_value(value: &OracleValue) -> String {
    serde_json::to_string(value).unwrap_or_else(|_| "<unserializable>".to_string())
}

impl OracleSnapshot {
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("oracle snapshot is serializable")
    }

    pub fn from_json(input: &str) -> Result<Self, serde_json::Error> {
        serde_json::from_str(input)
    }
}
