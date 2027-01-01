// SPDX-License-Identifier: AGPL-3.0-only
//! Headless `IpcHandler` registry and lifecycle management.
//!
//! Quickshell exposes QML `IpcHandler` objects through an out-of-process IPC
//! socket. This module implements the engine-side registry that the future
//! Unix-socket transport (and the `Kani` CLI) will drive: typed functions,
//! read-only properties and signal subscriptions with explicit registration,
//! call/prop-get APIs, per-client listener detachment, and automatic
//! deregistration when objects are destroyed or an instance reloads.
//!
//! No socket is opened here; everything is headless and deterministic.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::fmt;
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard};

use qml_runtime::{Engine, ObjectId, QmlValue};
use qml_syntax::PropertyKind;
use serde_json::Value;

/// Types supported by the Quickshell IPC value protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum IpcType {
    String,
    Int,
    Real,
    Bool,
    Color,
    Void,
    /// Dynamic/unknown (`var` or an untyped QML parameter).
    Any,
}

impl IpcType {
    /// Parse a QML type annotation (`string`, `int`, `bool`, `real`, `color`,
    /// `void`). Unknown names map to [`IpcType::Any`].
    pub fn parse(name: &str) -> Self {
        match name.trim().to_ascii_lowercase().as_str() {
            "string" => Self::String,
            "int" | "uint" | "long" => Self::Int,
            "real" | "double" | "float" => Self::Real,
            "bool" | "boolean" => Self::Bool,
            "color" => Self::Color,
            "void" => Self::Void,
            _ => Self::Any,
        }
    }

    pub fn from_property_kind(kind: PropertyKind) -> Self {
        match kind {
            PropertyKind::Int => Self::Int,
            PropertyKind::Real => Self::Real,
            PropertyKind::Bool => Self::Bool,
            PropertyKind::String | PropertyKind::Url => Self::String,
            PropertyKind::Color => Self::Color,
            _ => Self::Any,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::String => "string",
            Self::Int => "int",
            Self::Real => "real",
            Self::Bool => "bool",
            Self::Color => "color",
            Self::Void => "void",
            Self::Any => "var",
        }
    }
}

/// Typed parameter declaration for an IPC function or signal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IpcParam {
    pub name: String,
    pub ty: IpcType,
}

impl IpcParam {
    pub fn new(name: impl Into<String>, ty: IpcType) -> Self {
        Self {
            name: name.into(),
            ty,
        }
    }
}

/// Typed IPC function registration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IpcFunctionSpec {
    pub name: String,
    pub params: Vec<IpcParam>,
    pub returns: IpcType,
}

impl IpcFunctionSpec {
    pub fn new(name: impl Into<String>, params: Vec<IpcParam>, returns: IpcType) -> Self {
        Self {
            name: name.into(),
            params,
            returns,
        }
    }
}

/// Typed IPC property registration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IpcPropertySpec {
    pub name: String,
    pub ty: IpcType,
    pub readonly: bool,
}

impl IpcPropertySpec {
    pub fn new(name: impl Into<String>, ty: IpcType, readonly: bool) -> Self {
        Self {
            name: name.into(),
            ty,
            readonly,
        }
    }
}

/// Typed IPC signal registration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IpcSignalSpec {
    pub name: String,
    pub params: Vec<IpcParam>,
}

impl IpcSignalSpec {
    pub fn new(name: impl Into<String>, params: Vec<IpcParam>) -> Self {
        Self {
            name: name.into(),
            params,
        }
    }
}

/// Introspection snapshot of one registered handler.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IpcHandlerInfo {
    pub target: String,
    pub object: Option<ObjectId>,
    pub enabled: bool,
    pub generation: u64,
    pub functions: Vec<IpcFunctionSpec>,
    pub properties: Vec<IpcPropertySpec>,
    pub signals: Vec<IpcSignalSpec>,
}

/// A pending signal event delivered to an IPC subscriber.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IpcSignalEvent {
    pub subscription_id: u64,
    pub client_id: u64,
    pub target: String,
    pub signal: String,
    pub args: Vec<Value>,
}

/// Errors returned by IPC registry operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IpcError {
    UnknownTarget(String),
    Disabled(String),
    UnknownFunction { target: String, function: String },
    UnknownProperty { target: String, property: String },
    UnknownSignal { target: String, signal: String },
    NoBackingObject(String),
    ArgCount { expected: usize, got: usize },
    ArgType {
        index: usize,
        name: String,
        expected: IpcType,
    },
    Invoke(String),
    UnknownSubscription(u64),
}

impl fmt::Display for IpcError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownTarget(target) => write!(f, "IPC target '{target}' not found"),
            Self::Disabled(target) => write!(f, "IPC target '{target}' is disabled"),
            Self::UnknownFunction { target, function } => {
                write!(f, "IPC function '{target}.{function}' not found")
            }
            Self::UnknownProperty { target, property } => {
                write!(f, "IPC property '{target}.{property}' not found")
            }
            Self::UnknownSignal { target, signal } => {
                write!(f, "IPC signal '{target}.{signal}' not found")
            }
            Self::NoBackingObject(target) => {
                write!(f, "IPC target '{target}' has no QML object backing")
            }
            Self::ArgCount { expected, got } => {
                write!(f, "expected {expected} arguments, got {got}")
            }
            Self::ArgType {
                index,
                name,
                expected,
            } => write!(
                f,
                "argument {index} ('{name}') must be of type {}",
                expected.as_str()
            ),
            Self::Invoke(message) => write!(f, "IPC invocation failed: {message}"),
            Self::UnknownSubscription(id) => write!(f, "unknown IPC subscription {id}"),
        }
    }
}

impl std::error::Error for IpcError {}

/// Aggregated registry counters for tests and leak diagnostics.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IpcStats {
    pub generation: u64,
    pub handlers: usize,
    pub functions: usize,
    pub properties: usize,
    pub signals: usize,
    pub clients: usize,
    pub subscriptions: usize,
    pub pending_events: usize,
    pub registered_handlers: u64,
    pub unregistered_handlers: u64,
    pub subscribed_signals: u64,
    pub removed_subscriptions: u64,
    pub dispatched_signals: u64,
    pub delivered_events: u64,
}

#[derive(Debug, Clone)]
struct HandlerEntry {
    object: Option<ObjectId>,
    enabled: bool,
    generation: u64,
    functions: BTreeMap<String, IpcFunctionSpec>,
    properties: BTreeMap<String, IpcPropertySpec>,
    signals: BTreeMap<String, IpcSignalSpec>,
}

#[derive(Debug, Clone)]
struct IpcSubscription {
    client_id: u64,
    target: String,
    object: Option<ObjectId>,
    signal: String,
    generation: u64,
    oneshot: bool,
}

#[derive(Debug, Clone, Default)]
struct ClientState {
    subscriptions: BTreeSet<u64>,
}

/// Mutable IPC handler/subscription registry. Kept behind an `Arc<Mutex<_>>`
/// in [`crate::Runtime`] so a socket transport thread can share it later.
#[derive(Debug)]
pub struct IpcRegistry {
    handlers: BTreeMap<String, HandlerEntry>,
    object_targets: HashMap<ObjectId, String>,
    clients: HashMap<u64, ClientState>,
    subscriptions: BTreeMap<u64, IpcSubscription>,
    subscriptions_by_target: HashMap<String, BTreeSet<u64>>,
    events: VecDeque<IpcSignalEvent>,
    next_subscription: u64,
    generation: u64,
    registered_handlers: u64,
    unregistered_handlers: u64,
    subscribed_signals: u64,
    removed_subscriptions: u64,
    dispatched_signals: u64,
    delivered_events: u64,
}

impl Default for IpcRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl IpcRegistry {
    pub fn new() -> Self {
        Self {
            handlers: BTreeMap::new(),
            object_targets: HashMap::new(),
            clients: HashMap::new(),
            subscriptions: BTreeMap::new(),
            subscriptions_by_target: HashMap::new(),
            events: VecDeque::new(),
            next_subscription: 1,
            generation: 1,
            registered_handlers: 0,
            unregistered_handlers: 0,
            subscribed_signals: 0,
            removed_subscriptions: 0,
            dispatched_signals: 0,
            delivered_events: 0,
        }
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Align the registry with an externally tracked generation (used when a
    /// reloaded Runtime attaches to an existing socket server). Handlers are
    /// tagged with the new generation and old subscriptions stay detached.
    pub fn sync_generation(&mut self, generation: u64) {
        if generation > self.generation {
            self.generation = generation;
            for entry in self.handlers.values_mut() {
                entry.generation = generation;
            }
        }
    }

    /// Start a new instance generation: removes every handler and detaches
    /// every client subscription from the previous generation.
    pub fn next_generation(&mut self) -> u64 {
        self.clear_handlers();
        self.clear_subscriptions();
        self.events.clear();
        self.generation += 1;
        self.generation
    }

    /// Remove all handlers and detach their subscriptions without changing
    /// the generation number.
    pub fn clear_handlers(&mut self) {
        let targets: Vec<String> = self.handlers.keys().cloned().collect();
        for target in targets {
            self.remove_handler_entry(&target, true);
        }
        self.object_targets.clear();
    }

    /// Remove every subscription and pending signal event.
    pub fn clear_subscriptions(&mut self) {
        let ids: Vec<u64> = self.subscriptions.keys().copied().collect();
        for id in ids {
            self.remove_subscription_internal(id, true);
        }
        self.subscriptions_by_target.clear();
        self.events.clear();
        for client in self.clients.values_mut() {
            client.subscriptions.clear();
        }
    }

    /// Clear handlers, clients, subscriptions and pending events.
    pub fn clear(&mut self) {
        self.clear_handlers();
        self.clear_subscriptions();
        self.clients.clear();
    }

    /// Register or update a manual handler target schema.
    pub fn register_target(&mut self, target: impl Into<String>, object: Option<ObjectId>) {
        let target = target.into();
        self.ensure_handler(&target, object);
    }

    /// Ensure a handler entry exists, tracking statistics if new.
    fn ensure_handler(&mut self, target: &str, object: Option<ObjectId>) -> &mut HandlerEntry {
        if !self.handlers.contains_key(target) {
            self.registered_handlers += 1;
        }
        let generation = self.generation;
        let entry = self.handlers.entry(target.to_string()).or_insert_with(|| HandlerEntry {
            object,
            enabled: true,
            generation,
            functions: BTreeMap::new(),
            properties: BTreeMap::new(),
            signals: BTreeMap::new(),
        });
        if object.is_some() {
            entry.object = object;
        }
        if let Some(object) = object {
            self.object_targets.insert(object, target.to_string());
        }
        entry
    }

    /// Register or replace a typed function declaration on `target`.
    pub fn register_function(
        &mut self,
        target: &str,
        spec: IpcFunctionSpec,
    ) -> Result<(), IpcError> {
        let name = spec.name.clone();
        let entry = self.ensure_handler(target, None);
        entry.functions.insert(name, spec);
        Ok(())
    }

    /// Register or replace a typed property declaration on `target`.
    pub fn register_property(
        &mut self,
        target: &str,
        spec: IpcPropertySpec,
    ) -> Result<(), IpcError> {
        let name = spec.name.clone();
        let entry = self.ensure_handler(target, None);
        entry.properties.insert(name, spec);
        Ok(())
    }

    /// Register or replace a typed signal declaration on `target`.
    pub fn register_signal(
        &mut self,
        target: &str,
        spec: IpcSignalSpec,
    ) -> Result<(), IpcError> {
        let name = spec.name.clone();
        let entry = self.ensure_handler(target, None);
        if !entry.signals.contains_key(&name) {
            // A new signal schema does not automatically subscribe anything,
            // but keep declarations deterministic.
        }
        entry.signals.insert(name, spec);
        Ok(())
    }

    /// Set the enabled flag on an existing handler.
    pub fn set_enabled(&mut self, target: &str, enabled: bool) -> bool {
        if let Some(entry) = self.handlers.get_mut(target) {
            entry.enabled = enabled;
            true
        } else {
            false
        }
    }

    /// Mirror an `IpcHandler` QML object into the registry.
    pub fn sync_handler(&mut self, engine: &Engine, object: ObjectId) -> bool {
        let Some(obj) = engine.object(object) else {
            self.unregister_object(object);
            return false;
        };
        if obj.type_name != "IpcHandler" {
            return false;
        }
        let mut target = engine
            .get_property(object, "target")
            .ok()
            .map(|value| value.to_js_string())
            .unwrap_or_default();
        target = target.trim().to_string();
        if target.is_empty() {
            if let Some(previous) = self.object_targets.get(&object).cloned() {
                self.remove_handler_entry(&previous, true);
            }
            return false;
        }
        let enabled = engine
            .get_property(object, "enabled")
            .ok()
            .map(|value| value.is_truthy())
            .unwrap_or(true);
        if let Some(object_index) = engine.object(object) {
            let functions = object_index
                .functions
                .iter()
                .map(|(name, def)| {
                    let spec = IpcFunctionSpec {
                        name: name.clone(),
                        params: def
                            .params
                            .iter()
                            .map(|param| IpcParam::new(param.clone(), IpcType::Any))
                            .collect(),
                        returns: def
                            .return_type
                            .as_deref()
                            .map(IpcType::parse)
                            .unwrap_or(IpcType::Any),
                    };
                    (name.clone(), spec)
                })
                .collect::<BTreeMap<_, _>>();
            let properties = object_index
                .properties
                .iter()
                .map(|property| {
                    let spec = IpcPropertySpec {
                        name: property.name.clone(),
                        ty: IpcType::from_property_kind(property.kind),
                        readonly: property.readonly,
                    };
                    (property.name.clone(), spec)
                })
                .collect::<BTreeMap<_, _>>();
            let signals = object_index
                .signals
                .iter()
                .map(|(name, signal)| {
                    let spec = IpcSignalSpec {
                        name: name.clone(),
                        params: signal
                            .params
                            .iter()
                            .map(|param| IpcParam::new(param.clone(), IpcType::Any))
                            .collect(),
                    };
                    (name.clone(), spec)
                })
                .collect::<BTreeMap<_, _>>();
            let previous_target = self.object_targets.get(&object).cloned();
            if let Some(previous) = previous_target {
                if previous != target {
                    if self
                        .handlers
                        .get(&previous)
                        .is_some_and(|entry| entry.object == Some(object))
                    {
                        self.remove_handler_entry(&previous, true);
                    }
                }
            }
            if let Some(existing) = self.handlers.get(&target) {
                if existing.object != Some(object) {
                    let old_object = existing.object;
                    self.remove_handler_entry(&target, true);
                    if let Some(old_object) = old_object {
                        if self.object_targets.get(&old_object) == Some(&target) {
                            self.object_targets.remove(&old_object);
                        }
                    }
                }
            }
            let generation = self
                .handlers
                .get(&target)
                .map(|entry| entry.generation)
                .unwrap_or(self.generation);
            if !self.handlers.contains_key(&target) {
                self.registered_handlers += 1;
            }
            self.handlers.insert(
                target.clone(),
                HandlerEntry {
                    object: Some(object),
                    enabled,
                    generation,
                    functions,
                    properties,
                    signals,
                },
            );
            self.object_targets.insert(object, target);
            return true;
        }
        false
    }

    fn remove_handler_entry(&mut self, target: &str, detach_subscriptions: bool) -> bool {
        let Some(entry) = self.handlers.remove(target) else {
            return false;
        };
        self.unregistered_handlers += 1;
        if let Some(object) = entry.object {
            if self.object_targets.get(&object).map(String::as_str) == Some(target) {
                self.object_targets.remove(&object);
            }
        }
        if detach_subscriptions {
            if let Some(ids) = self.subscriptions_by_target.remove(target) {
                for id in ids {
                    self.remove_subscription_internal(id, false);
                }
            }
        }
        true
    }

    /// Remove a target handler and detach every subscription to it.
    pub fn unregister_handler(&mut self, target: &str) -> bool {
        self.remove_handler_entry(target, true)
    }

    /// Remove the handler owned by `object`, detaching subscriptions. Safe to
    /// call multiple times and for objects that never registered.
    pub fn unregister_object(&mut self, object: ObjectId) -> usize {
        let mut removed = 0usize;
        if let Some(target) = self.object_targets.remove(&object) {
            if self.remove_handler_entry(&target, true) {
                removed += 1;
            }
        }
        let stray: Vec<String> = self
            .handlers
            .iter()
            .filter(|(_, entry)| entry.object == Some(object))
            .map(|(target, _)| target.clone())
            .collect();
        for target in stray {
            if self.remove_handler_entry(&target, true) {
                removed += 1;
            }
        }
        removed
    }

    fn ensure_client(&mut self, client_id: u64) {
        self.clients.entry(client_id).or_default();
    }

    /// Register a client connection id (idempotent). Returns true if new.
    pub fn connect_client(&mut self, client_id: u64) -> bool {
        if self.clients.contains_key(&client_id) {
            false
        } else {
            self.clients.insert(client_id, ClientState::default());
            true
        }
    }

    /// Disconnect a client, detaching all of its subscriptions (and dropping
    /// its queued events). Returns the number of subscriptions removed.
    pub fn disconnect_client(&mut self, client_id: u64) -> usize {
        let Some(client) = self.clients.remove(&client_id) else {
            return 0;
        };
        let mut removed = 0usize;
        for id in client.subscriptions {
            if self.remove_subscription_internal(id, true) {
                removed += 1;
            }
        }
        self.events.retain(|event| event.client_id != client_id);
        removed
    }

    /// Subscribe `client_id` to a handler signal (continuous stream).
    pub fn subscribe(
        &mut self,
        client_id: u64,
        target: &str,
        signal: &str,
    ) -> Result<u64, IpcError> {
        self.subscribe_internal(client_id, target, signal, false)
    }

    /// Subscribe for a single signal delivery (`Kani ipc wait` semantics).
    pub fn subscribe_wait(
        &mut self,
        client_id: u64,
        target: &str,
        signal: &str,
    ) -> Result<u64, IpcError> {
        self.subscribe_internal(client_id, target, signal, true)
    }

    fn subscribe_internal(
        &mut self,
        client_id: u64,
        target: &str,
        signal: &str,
        oneshot: bool,
    ) -> Result<u64, IpcError> {
        let entry = self
            .handlers
            .get(target)
            .ok_or_else(|| IpcError::UnknownTarget(target.to_string()))?;
        if !entry.enabled {
            return Err(IpcError::Disabled(target.to_string()));
        }
        if !entry.signals.contains_key(signal) {
            return Err(IpcError::UnknownSignal {
                target: target.to_string(),
                signal: signal.to_string(),
            });
        }
        let object = entry.object;
        let generation = entry.generation;
        self.ensure_client(client_id);
        let id = self.next_subscription;
        self.next_subscription += 1;
        let subscription = IpcSubscription {
            client_id,
            target: target.to_string(),
            object,
            signal: signal.to_string(),
            generation,
            oneshot,
        };
        self.subscriptions.insert(id, subscription);
        self.subscriptions_by_target
            .entry(target.to_string())
            .or_default()
            .insert(id);
        if let Some(client) = self.clients.get_mut(&client_id) {
            client.subscriptions.insert(id);
        }
        self.subscribed_signals += 1;
        Ok(id)
    }

    fn remove_subscription_internal(&mut self, id: u64, remove_events: bool) -> bool {
        let Some(subscription) = self.subscriptions.remove(&id) else {
            return false;
        };
        self.removed_subscriptions += 1;
        if let Some(set) = self.subscriptions_by_target.get_mut(&subscription.target) {
            set.remove(&id);
            if set.is_empty() {
                self.subscriptions_by_target.remove(&subscription.target);
            }
        }
        if let Some(client) = self.clients.get_mut(&subscription.client_id) {
            client.subscriptions.remove(&id);
        }
        if remove_events {
            self.events.retain(|event| event.subscription_id != id);
        }
        true
    }

    /// Remove one subscription.
    pub fn unsubscribe(&mut self, subscription_id: u64) -> bool {
        self.remove_subscription_internal(subscription_id, true)
    }

    /// Remove one subscription scoped to a client.
    pub fn unsubscribe_for_client(&mut self, client_id: u64, subscription_id: u64) -> bool {
        self.subscriptions
            .get(&subscription_id)
            .is_some_and(|sub| sub.client_id == client_id)
            && self.remove_subscription_internal(subscription_id, true)
    }

    /// Deliver a signal emission to matching subscriptions, queueing events
    /// for polling by the transport. Returns the number of events queued.
    pub fn dispatch_signal(&mut self, object: ObjectId, signal: &str, args: &[Value]) -> usize {
        self.dispatched_signals += 1;
        let Some(target) = self.object_targets.get(&object).cloned() else {
            return 0;
        };
        let Some(entry) = self.handlers.get(&target) else {
            return 0;
        };
        if !entry.enabled || !entry.signals.contains_key(signal) {
            return 0;
        }
        let generation = entry.generation;
        let Some(ids) = self.subscriptions_by_target.get(&target).cloned() else {
            return 0;
        };
        let mut oneshots = Vec::new();
        let mut delivered = 0usize;
        for id in ids {
            let Some(subscription) = self.subscriptions.get(&id).cloned() else {
                continue;
            };
            if subscription.signal != signal
                || subscription.generation != generation
                || subscription.object != Some(object)
            {
                continue;
            }
            let event = IpcSignalEvent {
                subscription_id: id,
                client_id: subscription.client_id,
                target: target.clone(),
                signal: signal.to_string(),
                args: args.to_vec(),
            };
            self.events.push_back(event);
            delivered += 1;
            if subscription.oneshot {
                oneshots.push(id);
            }
        }
        for id in oneshots {
            self.remove_subscription_internal(id, false);
        }
        self.delivered_events += delivered as u64;
        delivered
    }

    /// Drain queued signal events, optionally only for one client.
    pub fn take_events(&mut self, client_id: Option<u64>) -> Vec<IpcSignalEvent> {
        let mut taken = Vec::new();
        let mut kept = VecDeque::new();
        while let Some(event) = self.events.pop_front() {
            if client_id.is_none() || event.client_id == client_id.unwrap() {
                taken.push(event);
            } else {
                kept.push_back(event);
            }
        }
        self.events = kept;
        taken
    }

    /// Call a registered QML function with typed argument validation.
    ///
    /// The caller is responsible for calling `Engine::flush` afterwards if
    /// queued signal handlers/subscribers should observe side effects; the
    /// runtime convenience method [`crate::Runtime::ipc_call`] does this
    /// without holding the registry lock during flush.
    pub(crate) fn prepare_call(
        &self,
        target: &str,
        function: &str,
        args: &[Value],
    ) -> Result<(ObjectId, IpcFunctionSpec, Vec<QmlValue>), IpcError> {
        let entry = self
            .handlers
            .get(target)
            .ok_or_else(|| IpcError::UnknownTarget(target.to_string()))?;
        if !entry.enabled {
            return Err(IpcError::Disabled(target.to_string()));
        }
        let spec = entry
            .functions
            .get(function)
            .cloned()
            .ok_or_else(|| IpcError::UnknownFunction {
                target: target.to_string(),
                function: function.to_string(),
            })?;
        let object = entry
            .object
            .ok_or_else(|| IpcError::NoBackingObject(target.to_string()))?;
        if spec.params.len() != args.len() {
            return Err(IpcError::ArgCount {
                expected: spec.params.len(),
                got: args.len(),
            });
        }
        let mut qml_args = Vec::with_capacity(args.len());
        for (index, (param, value)) in spec.params.iter().zip(args).enumerate() {
            qml_args.push(json_to_qml_typed(value, param.ty).map_err(|_| IpcError::ArgType {
                index,
                name: param.name.clone(),
                expected: param.ty,
            })?);
        }
        Ok((object, spec, qml_args))
    }

    pub fn call(
        &self,
        engine: &mut Engine,
        target: &str,
        function: &str,
        args: &[Value],
    ) -> Result<Value, IpcError> {
        let (object, spec, qml_args) = self.prepare_call(target, function, args)?;
        let result = engine
            .invoke(object, function, qml_args)
            .map_err(|error| IpcError::Invoke(error.to_string()))?;
        encode_call_result(&spec, &result)
    }

    /// Read a registered property from the backing QML object.
    pub fn prop_get(
        &self,
        engine: &Engine,
        target: &str,
        property: &str,
    ) -> Result<Value, IpcError> {
        let entry = self
            .handlers
            .get(target)
            .ok_or_else(|| IpcError::UnknownTarget(target.to_string()))?;
        if !entry.enabled {
            return Err(IpcError::Disabled(target.to_string()));
        }
        let spec = entry
            .properties
            .get(property)
            .cloned()
            .ok_or_else(|| IpcError::UnknownProperty {
                target: target.to_string(),
                property: property.to_string(),
            })?;
        let object = entry
            .object
            .ok_or_else(|| IpcError::NoBackingObject(target.to_string()))?;
        let value = engine
            .get_property(object, property)
            .map_err(|error| IpcError::Invoke(error.to_string()))?;
        qml_to_json_typed(&value, spec.ty)
    }

    /// Snapshot of all registered handlers (sorted by target).
    pub fn handlers(&self) -> Vec<IpcHandlerInfo> {
        self.handlers
            .iter()
            .map(|(target, entry)| IpcHandlerInfo {
                target: target.clone(),
                object: entry.object,
                enabled: entry.enabled,
                generation: entry.generation,
                functions: entry.functions.values().cloned().collect(),
                properties: entry.properties.values().cloned().collect(),
                signals: entry.signals.values().cloned().collect(),
            })
            .collect()
    }

    pub fn stats(&self) -> IpcStats {
        let mut functions = 0;
        let mut properties = 0;
        let mut signals = 0;
        for entry in self.handlers.values() {
            functions += entry.functions.len();
            properties += entry.properties.len();
            signals += entry.signals.len();
        }
        IpcStats {
            generation: self.generation,
            handlers: self.handlers.len(),
            functions,
            properties,
            signals,
            clients: self.clients.len(),
            subscriptions: self.subscriptions.len(),
            pending_events: self.events.len(),
            registered_handlers: self.registered_handlers,
            unregistered_handlers: self.unregistered_handlers,
            subscribed_signals: self.subscribed_signals,
            removed_subscriptions: self.removed_subscriptions,
            dispatched_signals: self.dispatched_signals,
            delivered_events: self.delivered_events,
        }
    }
}

/// Coerce a JSON value into a QML value for an IPC parameter type.
fn json_to_qml_typed(value: &Value, ty: IpcType) -> Result<QmlValue, ()> {
    match ty {
        IpcType::Void => Ok(QmlValue::Undefined),
        IpcType::String | IpcType::Color => match value {
            Value::String(text) => Ok(QmlValue::String(text.clone())),
            _ => Err(()),
        },
        IpcType::Bool => match value {
            Value::Bool(flag) => Ok(QmlValue::Bool(*flag)),
            _ => Err(()),
        },
        IpcType::Int => match value {
            Value::Number(number) => number
                .as_i64()
                .map(|n| QmlValue::Number(n as f64))
                .or_else(|| number.as_f64().map(|n| QmlValue::Number(n.trunc())))
                .ok_or(()),
            _ => Err(()),
        },
        IpcType::Real => match value {
            Value::Number(number) => number.as_f64().map(QmlValue::Number).ok_or(()),
            _ => Err(()),
        },
        IpcType::Any => Ok(json_to_qml_generic(value)),
    }
}

/// Convert a QML return value into JSON according to the declared type.
pub(crate) fn encode_call_result(
    spec: &IpcFunctionSpec,
    value: &QmlValue,
) -> Result<Value, IpcError> {
    qml_to_json_typed(value, spec.returns)
}

fn qml_to_json_typed(value: &QmlValue, ty: IpcType) -> Result<Value, IpcError> {
    match ty {
        IpcType::Void => Ok(Value::Null),
        IpcType::String | IpcType::Color => match value {
            QmlValue::Undefined | QmlValue::Null => Ok(Value::Null),
            other => Ok(Value::String(other.to_js_string())),
        },
        IpcType::Bool => Ok(Value::Bool(value.is_truthy())),
        IpcType::Int => {
            let number = value.to_number_js();
            if number.is_finite() {
                Ok(Value::Number(serde_json::Number::from(number.trunc() as i64)))
            } else {
                Err(IpcError::Invoke("non-numeric int return value".into()))
            }
        }
        IpcType::Real => {
            let number = value.to_number_js();
            Ok(Value::Number(serde_json::Number::from_f64(number).unwrap_or_else(|| 0.into())))
        }
        IpcType::Any => Ok(qml_value_to_json(value)),
    }
}

/// Convert a QML value to a generic JSON value.
pub fn qml_value_to_json(value: &QmlValue) -> Value {
    match value {
        QmlValue::Undefined | QmlValue::Null => Value::Null,
        QmlValue::Bool(flag) => Value::Bool(*flag),
        QmlValue::Number(number) => {
            if number.is_finite()
                && number.fract() == 0.0
                && *number >= i64::MIN as f64
                && *number <= i64::MAX as f64
            {
                Value::Number(serde_json::Number::from(*number as i64))
            } else {
                Value::Number(
                    serde_json::Number::from_f64(*number).unwrap_or_else(|| 0.into()),
                )
            }
        }
        QmlValue::String(text) => Value::String(text.clone()),
        QmlValue::Array(items) => Value::Array(items.iter().map(qml_value_to_json).collect()),
        QmlValue::Map(map) => {
            let mut out = serde_json::Map::new();
            for (key, item) in map {
                out.insert(key.clone(), qml_value_to_json(item));
            }
            Value::Object(out)
        }
        QmlValue::Object(_) | QmlValue::Function(_) => Value::Null,
    }
}

/// Convert a generic JSON value to a QML value.
pub fn json_to_qml_generic(value: &Value) -> QmlValue {
    match value {
        Value::Null => QmlValue::Null,
        Value::Bool(flag) => QmlValue::Bool(*flag),
        Value::Number(number) => QmlValue::Number(number.as_f64().unwrap_or(0.0)),
        Value::String(text) => QmlValue::String(text.clone()),
        Value::Array(items) => QmlValue::Array(items.iter().map(json_to_qml_generic).collect()),
        Value::Object(map) => {
            let mut out = BTreeMap::new();
            for (key, item) in map {
                out.insert(key.clone(), json_to_qml_generic(item));
            }
            QmlValue::Map(out)
        }
    }
}

pub(crate) fn lock_registry(registry: &Arc<Mutex<IpcRegistry>>) -> MutexGuard<'_, IpcRegistry> {
    registry.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Install native hooks that mirror QML `IpcHandler` objects into `registry`
/// and forward dispatched signals to subscribers.
pub(crate) fn install_ipc_hooks(
    engine: &mut Engine,
    registry: Arc<Mutex<IpcRegistry>>,
    pending: Rc<RefCell<std::collections::HashSet<ObjectId>>>,
) {
    let factory_pending = pending.clone();
    engine.register_native_factory("IpcHandler", move |engine, object| {
        factory_pending.borrow_mut().insert(object);
        for property in ["target", "enabled"] {
            let pending = factory_pending.clone();
            engine.register_native_property_listener(
                object,
                property,
                move |_engine, object, _name, _value| {
                    pending.borrow_mut().insert(object);
                },
            );
        }
    });

    let flush_registry = registry.clone();
    let flush_pending = pending;
    engine.register_native_flush_hook(move |engine| {
        let ids: Vec<ObjectId> = {
            let mut pending = flush_pending.borrow_mut();
            pending.drain().collect()
        };
        if ids.is_empty() {
            return;
        }
        let mut registry = lock_registry(&flush_registry);
        for object in ids {
            if engine.object(object).is_some() {
                registry.sync_handler(engine, object);
            } else {
                registry.unregister_object(object);
            }
        }
    });

    let signal_registry = registry;
    engine.register_native_signal_hook(move |_engine, object, signal, args| {
        let json_args: Vec<Value> = args.iter().map(qml_value_to_json).collect();
        let mut registry = lock_registry(&signal_registry);
        registry.dispatch_signal(object, signal, &json_args);
    });
}

// ===========================================================================
// Unix-socket transport for IpcHandler (`Kani ipc` / Quickshell-compatible
// per-instance runtime socket). The listener runs on a background thread and
// never touches the QML engine directly: requests are delivered to the owning
// Runtime through a channel and processed on the engine thread by
// `Runtime::poll_ipc` / `Runtime::tick`.
// ===========================================================================

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::thread::{self, JoinHandle};
use std::time::Duration;

/// Name spoken in the JSON-lines capability handshake.
pub const IPC_PROTOCOL: &str = "kani-ipc";
/// Current wire protocol version.
pub const IPC_PROTOCOL_VERSION: u32 = 1;
/// Capabilities advertised by the server in the hello response.
pub const IPC_CAPABILITIES: &[&str] = &[
    "json-lines",
    "show",
    "call",
    "prop",
    "wait",
    "listen",
    "streaming",
    "status",
    "frames",
    "memory",
];

/// One request received from a socket client, handed to the engine thread.
pub struct IpcSocketRequest {
    pub client_id: u64,
    pub id: u64,
    pub op: IpcSocketOp,
    reply: SyncSender<Value>,
}

impl IpcSocketRequest {
    pub fn respond(self, result: Result<Value, String>) {
        let payload = match result {
            Ok(value) => serde_json::json!({
                "type": "response",
                "id": self.id,
                "ok": true,
                "result": value,
            }),
            Err(error) => serde_json::json!({
                "type": "response",
                "id": self.id,
                "ok": false,
                "error": error,
            }),
        };
        let _ = self.reply.send(payload);
    }
}

/// Operations carried over the Unix socket.
#[derive(Debug, Clone)]
pub enum IpcSocketOp {
    Show { target: String, name: String },
    Call { target: String, function: String, args: Vec<Value> },
    Prop { target: String, property: String },
    Subscribe { target: String, signal: String, oneshot: bool },
    Status,
    Frames { action: String, arg: String },
    Memory { action: String },
    Disconnect,
}

#[derive(Clone)]
struct ClientChannel {
    events: Sender<Value>,
}

struct ServerState {
    instance_id: String,
    incoming_tx: Sender<IpcSocketRequest>,
    incoming_rx: Mutex<Receiver<IpcSocketRequest>>,
    clients: Mutex<HashMap<u64, ClientChannel>>,
    threads: Mutex<Vec<JoinHandle<()>>>,
    next_client: AtomicU64,
    shutdown: AtomicBool,
    generation: AtomicU64,
    /// Optional callback invoked after a request is queued, so the host
    /// event loop can wake from a blocking wait immediately.
    request_waker: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
}

impl ServerState {
    fn wake(&self) {
        let waker = self
            .request_waker
            .lock()
            .ok()
            .and_then(|slot| slot.clone());
        if let Some(waker) = waker {
            waker();
        }
    }

    fn remove_client(&self, client_id: u64) {
        if let Ok(mut clients) = self.clients.lock() {
            clients.remove(&client_id);
        }
    }
}

struct ServerInner {
    path: PathBuf,
    state: Arc<ServerState>,
    accept: Mutex<Option<JoinHandle<()>>>,
    socket_id: Option<(u64, u64)>,
}

impl Drop for ServerInner {
    fn drop(&mut self) {
        self.state.shutdown.store(true, Ordering::SeqCst);
        if let Some(handle) = self.accept.lock().ok().and_then(|mut g| g.take()) {
            let _ = handle.join();
        }
        let threads: Vec<JoinHandle<()>> = self
            .state
            .threads
            .lock()
            .map(|mut g| std::mem::take(&mut *g))
            .unwrap_or_default();
        for handle in threads {
            let _ = handle.join();
        }
        if let Some((dev, ino)) = self.socket_id {
            use std::os::unix::fs::MetadataExt;
            if let Ok(meta) = std::fs::symlink_metadata(&self.path) {
                if meta.dev() == dev && meta.ino() == ino {
                    let _ = std::fs::remove_file(&self.path);
                }
            }
        }
    }
}

/// Handle to a running Unix-socket IPC server. Cloning shares the listener;
/// the socket is removed and worker threads are joined when the last handle
/// is dropped.
#[derive(Clone)]
pub struct IpcServer {
    inner: Arc<ServerInner>,
}

impl std::fmt::Debug for IpcServer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IpcServer")
            .field("path", &self.inner.path)
            .finish()
    }
}

impl IpcServer {
    /// Bind a Quickshell-compatible per-instance socket at `path` and start
    /// accepting clients in the background. A stale socket (no listener) is
    /// removed; a live socket yields `AddrInUse` instead of being clobbered.
    pub fn bind(path: impl Into<PathBuf>, instance_id: impl Into<String>) -> std::io::Result<Self> {
        let path = path.into();
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        if path.exists() {
            match UnixStream::connect(&path) {
                Ok(_) => {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::AddrInUse,
                        format!("IPC socket already in use: {}", path.display()),
                    ));
                }
                Err(_) => {
                    let _ = std::fs::remove_file(&path);
                }
            }
        }
        let listener = UnixListener::bind(&path)?;
        listener.set_nonblocking(true)?;
        use std::os::unix::fs::MetadataExt;
        let socket_id = std::fs::symlink_metadata(&path)
            .ok()
            .map(|meta| (meta.dev(), meta.ino()));
        let (incoming_tx, incoming_rx) = mpsc::channel();
        let state = Arc::new(ServerState {
            instance_id: instance_id.into(),
            incoming_tx,
            incoming_rx: Mutex::new(incoming_rx),
            clients: Mutex::new(HashMap::new()),
            threads: Mutex::new(Vec::new()),
            next_client: AtomicU64::new(1),
            shutdown: AtomicBool::new(false),
            generation: AtomicU64::new(1),
            request_waker: Mutex::new(None),
        });
        let accept_state = state.clone();
        let accept = thread::Builder::new()
            .name("Kani-ipc-accept".into())
            .spawn(move || accept_loop(listener, accept_state))?;
        Ok(Self {
            inner: Arc::new(ServerInner {
                path,
                state,
                accept: Mutex::new(Some(accept)),
                socket_id,
            }),
        })
    }

    pub fn path(&self) -> &Path {
        &self.inner.path
    }

    pub fn instance_id(&self) -> &str {
        &self.inner.state.instance_id
    }

    pub fn generation(&self) -> u64 {
        self.inner.state.generation.load(Ordering::SeqCst)
    }

    pub fn set_generation(&self, generation: u64) {
        self.inner.state.generation.store(generation, Ordering::SeqCst);
    }

    /// Install (or replace) the callback invoked whenever a client request
    /// is queued for the engine thread. Hosts wire this to their wakeup
    /// pipe/fd so a blocking event loop reacts to IPC immediately.
    pub fn set_request_waker(&self, waker: Arc<dyn Fn() + Send + Sync>) {
        if let Ok(mut slot) = self.inner.state.request_waker.lock() {
            *slot = Some(waker);
        }
    }

    /// Number of currently connected socket clients.
    pub fn client_count(&self) -> usize {
        self.inner
            .state
            .clients
            .lock()
            .map(|clients| clients.len())
            .unwrap_or(0)
    }

    /// Drain pending client requests without blocking the engine thread.
    pub fn take_requests(&self) -> Vec<IpcSocketRequest> {
        let mut requests = Vec::new();
        if let Ok(receiver) = self.inner.state.incoming_rx.lock() {
            while let Ok(request) = receiver.try_recv() {
                requests.push(request);
            }
        }
        requests
    }

    /// Queue an event line for a connected client. Returns false when the
    /// client has gone away (its channel is closed).
    pub fn send_event(&self, client_id: u64, event: Value) -> bool {
        let Ok(clients) = self.inner.state.clients.lock() else {
            return false;
        };
        clients
            .get(&client_id)
            .map(|client| client.events.send(event).is_ok())
            .unwrap_or(false)
    }

    /// Broadcast a lifecycle event (for example reload detachment) to every
    /// streaming client.
    pub fn broadcast_event(&self, event: Value) {
        let Ok(clients) = self.inner.state.clients.lock() else {
            return;
        };
        for client in clients.values() {
            let _ = client.events.send(event.clone());
        }
    }

    /// Notify listeners that the handler generation changed and old
    /// subscriptions were detached.
    pub fn notify_reload(&self, generation: u64) {
        self.broadcast_event(serde_json::json!({
            "type": "event",
            "event": "detached",
            "reason": "reload",
            "generation": generation,
        }));
    }

    /// Drop a client's channel and tell the runtime to detach its
    /// subscriptions.
    pub fn remove_client(&self, client_id: u64) {
        if let Ok(mut clients) = self.inner.state.clients.lock() {
            clients.remove(&client_id);
        }
    }

    /// Stop accepting, close connected sockets and remove the socket file.
    /// This is also called automatically when the last handle is dropped.
    pub fn shutdown(&self) {
        self.inner.state.shutdown.store(true, Ordering::SeqCst);
    }
}

fn accept_loop(listener: UnixListener, state: Arc<ServerState>) {
    while !state.shutdown.load(Ordering::SeqCst) {
        match listener.accept() {
            Ok((stream, _addr)) => {
                let client_id = state.next_client.fetch_add(1, Ordering::Relaxed);
                let (event_tx, event_rx) = mpsc::channel();
                if let Ok(mut clients) = state.clients.lock() {
                    clients.insert(client_id, ClientChannel { events: event_tx });
                }
                let thread_state = state.clone();
                if let Ok(handle) = thread::Builder::new()
                    .name(format!("Kani-ipc-{client_id}"))
                    .spawn(move || {
                        let _ = serve_client(stream, client_id, thread_state.clone(), event_rx);
                        thread_state.remove_client(client_id);
                        let _ = thread_state.incoming_tx.send(IpcSocketRequest {
                            client_id,
                            id: 0,
                            op: IpcSocketOp::Disconnect,
                            reply: mpsc::sync_channel(1).0,
                        });
                        thread_state.wake();
                    })
                {
                    if let Ok(mut threads) = state.threads.lock() {
                        threads.retain(|handle| !handle.is_finished());
                        threads.push(handle);
                    }
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(5));
            }
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => {
                if state.shutdown.load(Ordering::SeqCst) {
                    break;
                }
                thread::sleep(Duration::from_millis(10));
            }
        }
    }
}

fn write_json_line(stream: &mut UnixStream, value: &Value) -> std::io::Result<()> {
    let mut line = serde_json::to_vec(value).map_err(std::io::Error::other)?;
    line.push(b'\n');
    stream.write_all(&line)?;
    stream.flush()
}

fn serve_client(
    mut stream: UnixStream,
    client_id: u64,
    state: Arc<ServerState>,
    event_rx: Receiver<Value>,
) -> std::io::Result<()> {
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    let reader_stream = stream.try_clone()?;
    let _ = reader_stream.set_read_timeout(Some(Duration::from_millis(100)));
    let mut reader = BufReader::new(reader_stream);

    // Capability / version handshake.
    let line = read_line_checked(&mut reader, &state)?;
    let Some(line) = line else { return Ok(()) };
    let hello: Value = match serde_json::from_str(line.trim()) {
        Ok(value) => value,
        Err(err) => {
            let _ = write_json_line(
                &mut stream,
                &serde_json::json!({
                    "type": "hello",
                    "ok": false,
                    "error": format!("invalid hello: {err}"),
                }),
            );
            return Ok(());
        }
    };
    if hello.get("type").and_then(Value::as_str) != Some("hello")
        || hello.get("protocol").and_then(Value::as_str) != Some(IPC_PROTOCOL)
    {
        let _ = write_json_line(
            &mut stream,
            &serde_json::json!({
                "type": "hello",
                "ok": false,
                "error": "expected kani-ipc hello handshake",
                "protocol": IPC_PROTOCOL,
                "version": IPC_PROTOCOL_VERSION,
            }),
        );
        return Ok(());
    }
    let client_version = hello
        .get("version")
        .and_then(Value::as_u64)
        .unwrap_or(0) as u32;
    if client_version == 0 || client_version > IPC_PROTOCOL_VERSION {
        let _ = write_json_line(
            &mut stream,
            &serde_json::json!({
                "type": "hello",
                "ok": false,
                "error": format!("unsupported protocol version {client_version} (server speaks {IPC_PROTOCOL_VERSION})"),
                "protocol": IPC_PROTOCOL,
                "version": IPC_PROTOCOL_VERSION,
            }),
        );
        return Ok(());
    }
    write_json_line(
        &mut stream,
        &serde_json::json!({
            "type": "hello",
            "ok": true,
            "protocol": IPC_PROTOCOL,
            "version": IPC_PROTOCOL_VERSION,
            "capabilities": IPC_CAPABILITIES,
            "instance": state.instance_id,
            "generation": state.generation.load(Ordering::SeqCst),
        }),
    )?;

    loop {
        if state.shutdown.load(Ordering::SeqCst) {
            break;
        }
        let Some(line) = read_line_checked(&mut reader, &state)? else {
            break;
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let message: Value = match serde_json::from_str(trimmed) {
            Ok(value) => value,
            Err(err) => {
                write_json_line(
                    &mut stream,
                    &serde_json::json!({
                        "type": "response",
                        "id": 0,
                        "ok": false,
                        "error": format!("invalid JSON request: {err}"),
                    }),
                )?;
                continue;
            }
        };
        if message.get("type").and_then(Value::as_str) != Some("request") {
            continue;
        }
        let id = message.get("id").and_then(Value::as_u64).unwrap_or(0);
        let Some(op_name) = message.get("op").and_then(Value::as_str) else {
            write_json_line(
                &mut stream,
                &serde_json::json!({
                    "type": "response",
                    "id": id,
                    "ok": false,
                    "error": "missing request op",
                }),
            )?;
            continue;
        };
        let str_field = |name: &str| {
            message
                .get(name)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        let op = match op_name {
            "show" => IpcSocketOp::Show {
                target: str_field("target"),
                name: str_field("name"),
            },
            "call" => IpcSocketOp::Call {
                target: str_field("target"),
                function: str_field("function"),
                args: message
                    .get("args")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default(),
            },
            "prop" | "property" => IpcSocketOp::Prop {
                target: str_field("target"),
                property: str_field("property"),
            },
            "wait" => IpcSocketOp::Subscribe {
                target: str_field("target"),
                signal: str_field("signal"),
                oneshot: true,
            },
            "listen" => IpcSocketOp::Subscribe {
                target: str_field("target"),
                signal: str_field("signal"),
                oneshot: false,
            },
            "status" => IpcSocketOp::Status,
            "frames" => IpcSocketOp::Frames {
                action: str_field("action"),
                arg: str_field("arg"),
            },
            "memory" | "reclaim" => IpcSocketOp::Memory {
                action: if op_name == "reclaim" {
                    "reclaim".to_string()
                } else {
                    str_field("action")
                },
            },
            other => {
                write_json_line(
                    &mut stream,
                    &serde_json::json!({
                        "type": "response",
                        "id": id,
                        "ok": false,
                        "error": format!("unknown IPC command {other:?}"),
                    }),
                )?;
                continue;
            }
        };
        let is_subscribe = matches!(op, IpcSocketOp::Subscribe { .. });
        let oneshot = matches!(op, IpcSocketOp::Subscribe { oneshot: true, .. });
        let (reply_tx, reply_rx) = mpsc::sync_channel(1);
        if state
            .incoming_tx
            .send(IpcSocketRequest {
                client_id,
                id,
                op,
                reply: reply_tx,
            })
            .is_err()
        {
            break;
        }
        state.wake();
        let response = loop {
            if state.shutdown.load(Ordering::SeqCst) {
                return Ok(());
            }
            match reply_rx.recv_timeout(Duration::from_millis(100)) {
                Ok(response) => break response,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
            }
        };
        let ok = response.get("ok").and_then(Value::as_bool).unwrap_or(false);
        write_json_line(&mut stream, &response)?;
        if !is_subscribe || !ok {
            continue;
        }
        // Streaming subscription: relay signal events until the client goes
        // away, a wait is satisfied, or a reload detaches the generation.
        let mut probe = stream.try_clone()?;
        let _ = probe.set_read_timeout(Some(Duration::from_millis(1)));
        let mut scratch = [0u8; 1];
        loop {
            if state.shutdown.load(Ordering::SeqCst) {
                break;
            }
            match event_rx.recv_timeout(Duration::from_millis(50)) {
                Ok(event) => {
                    let detached = event.get("event").and_then(Value::as_str) == Some("detached");
                    if write_json_line(&mut stream, &event).is_err() {
                        break;
                    }
                    if oneshot || detached {
                        break;
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
            // Detect a peer that closed its half of the socket while idle.
            match probe.read(&mut scratch) {
                Ok(0) => break,
                Ok(_) => {}
                Err(err)
                    if matches!(
                        err.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) => {}
                Err(_) => break,
            }
        }
        if oneshot {
            break;
        }
    }
    Ok(())
}

fn read_line_checked(
    reader: &mut BufReader<UnixStream>,
    state: &ServerState,
) -> std::io::Result<Option<String>> {
    loop {
        if state.shutdown.load(Ordering::SeqCst) {
            return Ok(None);
        }
        let mut line = String::new();
        match reader.read_line(&mut line) {
            Ok(0) => return Ok(None),
            Ok(_) => return Ok(Some(line)),
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(err)
                if matches!(
                    err.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                continue;
            }
            Err(err) => return Err(err),
        }
    }
}
