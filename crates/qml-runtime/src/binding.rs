//! Binding records and dependency metadata.

use crate::object::{ObjectId, PropertyId, ScopeId};

/// Stable identifier of a binding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BindingId(pub u64);

/// Lifecycle state of a binding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BindingState {
    Clean,
    Dirty,
    Evaluating,
    Error,
}

/// Internal record of an installed binding.
#[derive(Debug, Clone)]
pub struct Binding {
    pub id: BindingId,
    pub target: PropertyId,
    pub source: String,
    pub line: Option<usize>,
    /// Optional lexical scope override (usage-site bindings in custom
    /// components resolve ids from the caller component scope).
    pub lexical_scope: Option<ScopeId>,
    pub deps: Vec<PropertyId>,
    pub state: BindingState,
    pub error: Option<String>,
    pub error_diagnostic: Option<String>,
    pub disabled: bool,
}

/// Public snapshot of a binding, useful for tests and diagnostics.
#[derive(Debug, Clone, PartialEq)]
pub struct BindingInfo {
    pub id: BindingId,
    pub target_object: ObjectId,
    pub target_property: String,
    pub source: String,
    pub line: Option<usize>,
    pub dependencies: Vec<(ObjectId, String)>,
    pub dirty: bool,
    pub error: Option<String>,
    pub disabled: bool,
}
