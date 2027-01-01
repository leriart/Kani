//! Headless QML engine: arena, reactive bindings, events, timers, animations.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use qml_syntax::{Document, ObjectDecl, PropertyKind, parse_str};

use crate::binding::{Binding, BindingId, BindingInfo, BindingState};
use crate::cache::{QmlCacheConfig, QmlCacheStats, QmlDiskCache};
use crate::error::{Diagnostic, LoadError, RuntimeError, Severity};
use crate::fast_hash::FastMap;
use crate::js::{FunctionInfo, JsEngine, JsError, JsFlow, JsHost, MiniJs};
use crate::loader::{ImportContext, LoadTxn};
use crate::object::{
    BuiltinKind, FunctionDef, Handler, ObjectId, Property, PropertyId, QmlObject, ScopeData,
    ScopeId, SignalDef, TypeMetadata, TypeRegistry,
};
use crate::value::{FunctionRef, QmlValue};

/// Native method callable from QML/JS on a specific object.
pub type NativeMethod =
    Rc<RefCell<dyn FnMut(&mut Engine, ObjectId, &[QmlValue]) -> Result<QmlValue, JsError>>>;

/// Native listener invoked after one of an object's properties changes.
pub type NativePropertyListener = Rc<RefCell<dyn FnMut(&mut Engine, ObjectId, &str, &QmlValue)>>;

/// Native factory run for every object of a registered type when created.
pub type NativeFactory = Rc<dyn Fn(&mut Engine, ObjectId)>;

/// Native global function callable by name from JS.
pub type NativeFunction =
    Rc<RefCell<dyn FnMut(&mut Engine, &[QmlValue]) -> Result<QmlValue, JsError>>>;

/// Native hook invoked when a specific object is destroyed.
pub type NativeDestroyHook = Rc<RefCell<dyn FnMut(&mut Engine, ObjectId)>>;

/// Native hook invoked whenever any object is destroyed.
pub type NativeGlobalDestroyHook = Rc<RefCell<dyn FnMut(&mut Engine, ObjectId)>>;

/// Native hook invoked when a signal is dispatched (queued signal delivery).
pub type NativeSignalHook = Rc<RefCell<dyn FnMut(&mut Engine, ObjectId, &str, &[QmlValue])>>;

/// Native hook invoked at the end of every `flush()`.
pub type NativeFlushHook = Rc<RefCell<dyn FnMut(&mut Engine)>>;

/// Engine configuration.
#[derive(Debug, Clone)]
pub struct EngineConfig {
    /// Strict loading rejects unknown types/properties/grouped assignments.
    pub strict: bool,
    /// Maximum work items processed in a single `flush()`.
    pub max_flush_steps: usize,
    /// Persistent QML disk cache configuration (disabled by default).
    pub qml_cache: QmlCacheConfig,
    /// Work units processed per `flush()`/`tick()` for asynchronous loaders.
    pub async_budget: usize,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            strict: true,
            max_flush_steps: 10_000,
            qml_cache: QmlCacheConfig::default(),
            async_budget: 64,
        }
    }
}

/// Pending signal delivery.
#[derive(Debug, Clone)]
pub(crate) struct PendingSignal {
    pub object: ObjectId,
    pub signal: String,
    pub args: Vec<QmlValue>,
}

/// Cached outcome of resolving an identifier against a scope object.
#[derive(Debug, Clone, Copy)]
pub(crate) enum IdentResolution {
    /// Resolved to this property slot on the scope chain.
    Property(PropertyId),
    /// Resolved to this object via the lexical id scope.
    Object(ObjectId),
}

#[derive(Debug, Clone)]
pub(crate) struct SignalConnection {
    pub object: ObjectId,
    pub signal: String,
    pub callback: QmlValue,
    pub scope: ObjectId,
}

#[derive(Debug, Clone)]
pub(crate) enum PendingEvent {
    Signal(PendingSignal),
    Completed(ObjectId),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SyntheticProperty {
    Children,
    Data,
    ChildrenRect,
}

impl SyntheticProperty {
    pub(crate) fn from_name(name: &str) -> Option<Self> {
        match name {
            "children" => Some(Self::Children),
            "data" => Some(Self::Data),
            "childrenRect" => Some(Self::ChildrenRect),
            _ => None,
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Children => "children",
            Self::Data => "data",
            Self::ChildrenRect => "childrenRect",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AliasTarget {
    Property(PropertyId),
    Object(ObjectId),
    Synthetic {
        object: ObjectId,
        property: SyntheticProperty,
    },
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct EasingSpec {
    pub curve: i32,
    pub amplitude: f64,
    pub period: f64,
    pub overshoot: f64,
}

impl Default for EasingSpec {
    fn default() -> Self {
        Self {
            curve: 0,
            amplitude: 1.0,
            period: 0.4,
            overshoot: 1.70158,
        }
    }
}

impl EasingSpec {
    pub fn ease(&self, t: f64) -> f64 {
        let t = t.clamp(0.0, 1.0);
        let in_pow = |power: f64| t.powf(power);
        let out_pow = |power: f64| 1.0 - (1.0 - t).powf(power);
        let in_out_pow = |power: f64| {
            if t < 0.5 {
                0.5 * (2.0 * t).powf(power)
            } else {
                1.0 - 0.5 * (2.0 - 2.0 * t).powf(power)
            }
        };
        match self.curve {
            1 => in_pow(2.0),
            2 => out_pow(2.0),
            3 => in_out_pow(2.0),
            4 => in_pow(3.0),
            5 => out_pow(3.0),
            6 => in_out_pow(3.0),
            7 => in_pow(4.0),
            8 => out_pow(4.0),
            9 => in_out_pow(4.0),
            10 => in_pow(5.0),
            11 => out_pow(5.0),
            12 => in_out_pow(5.0),
            13 => 1.0 - (t * std::f64::consts::FRAC_PI_2).cos(),
            14 => (t * std::f64::consts::FRAC_PI_2).sin(),
            15 => 0.5 * (1.0 - (t * std::f64::consts::PI).cos()),
            16 => {
                if t <= 0.0 {
                    0.0
                } else {
                    (2.0f64).powf(10.0 * (t - 1.0))
                }
            }
            17 => {
                if t >= 1.0 {
                    1.0
                } else {
                    1.0 - (2.0f64).powf(-10.0 * t)
                }
            }
            18 => {
                if t <= 0.0 {
                    0.0
                } else if t >= 1.0 {
                    1.0
                } else if t < 0.5 {
                    0.5 * (2.0f64).powf(20.0 * t - 10.0)
                } else {
                    1.0 - 0.5 * (2.0f64).powf(-20.0 * t + 10.0)
                }
            }
            19 => {
                let period = if self.period <= 0.0 { 0.4 } else { self.period };
                let s = period / 4.0;
                if t <= 0.0 {
                    0.0
                } else if t >= 1.0 {
                    1.0
                } else {
                    -self.amplitude
                        * (2.0f64).powf(10.0 * (t - 1.0))
                        * ((t - 1.0 - s) * std::f64::consts::TAU / period).sin()
                }
            }
            20 => {
                let period = if self.period <= 0.0 { 0.4 } else { self.period };
                let s = period / 4.0;
                if t <= 0.0 {
                    0.0
                } else if t >= 1.0 {
                    1.0
                } else {
                    self.amplitude
                        * (2.0f64).powf(-10.0 * t)
                        * ((t - s) * std::f64::consts::TAU / period).sin()
                        + 1.0
                }
            }
            21 => {
                let period = if self.period <= 0.0 { 0.4 } else { self.period };
                if t <= 0.0 {
                    0.0
                } else if t >= 1.0 {
                    1.0
                } else if t < 0.5 {
                    -0.5 * self.amplitude
                        * (2.0f64).powf(20.0 * t - 10.0)
                        * ((20.0 * t - 11.125) * std::f64::consts::TAU / (period * 2.0 / 3.0)).sin()
                } else {
                    self.amplitude
                        * 0.5
                        * (2.0f64).powf(-20.0 * t + 10.0)
                        * ((20.0 * t - 11.125) * std::f64::consts::TAU / (period * 2.0 / 3.0)).sin()
                        + 1.0
                }
            }
            22 => {
                let overshoot = self.overshoot.max(0.0);
                let c3 = overshoot + 1.0;
                c3 * t * t * t - overshoot * t * t
            }
            23 => {
                let overshoot = self.overshoot.max(0.0);
                let c3 = overshoot + 1.0;
                1.0 + c3 * (t - 1.0).powi(3) + overshoot * (t - 1.0).powi(2)
            }
            24 => {
                let overshoot = self.overshoot.max(0.0);
                let c1 = overshoot * 1.525;
                let c3 = c1 + 1.0;
                if t < 0.5 {
                    0.5 * ((2.0 * t).powi(3) * (c3 * 2.0 * t - c1))
                } else {
                    0.5 * ((2.0 * t - 2.0).powi(3) * (c3 * (2.0 * t - 2.0) + c1) + 2.0)
                }
            }
            _ => t,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct TimelineContext {
    pub target: Option<ObjectId>,
    pub property: Option<String>,
    pub from_default: Option<QmlValue>,
    pub to_default: Option<QmlValue>,
}

#[derive(Debug, Clone)]
pub(crate) struct TimelinePropertySpec {
    pub animation: ObjectId,
    pub target: Option<ObjectId>,
    pub property: String,
    pub from_prop: QmlValue,
    pub to_prop: QmlValue,
    pub easing: EasingSpec,
    pub direction: i32,
}

#[derive(Debug, Clone)]
pub(crate) struct TimelinePropertyRun {
    pub target: ObjectId,
    pub property: String,
    pub from_value: QmlValue,
    pub to_value: QmlValue,
    pub interpolation_to: QmlValue,
    pub easing: EasingSpec,
}

#[derive(Debug, Clone)]
pub(crate) enum TimelineKind {
    Property {
        spec: TimelinePropertySpec,
        run: Option<TimelinePropertyRun>,
    },
    Pause,
    Script {
        object: ObjectId,
        executed: bool,
    },
    Sequential {
        children: Vec<TimelineNode>,
        active: usize,
    },
    Parallel {
        children: Vec<TimelineNode>,
    },
}

#[derive(Debug, Clone)]
pub(crate) struct TimelineNode {
    pub object: ObjectId,
    pub kind: TimelineKind,
    pub duration: f64,
    pub elapsed: f64,
    pub loops: i64,
    pub completed_loops: i64,
    pub finished: bool,
}

/// Milliseconds until `node` next completes a step (loop boundary or
/// finish), or `None` for an unbounded/infinite timeline. Zero-duration
/// nodes report `0.0` (they must be advanced immediately).
pub(crate) fn timeline_remaining_ms(node: &TimelineNode) -> Option<f64> {
    if node.finished {
        return None;
    }
    if node.duration <= 0.0 {
        return Some(0.0);
    }
    if node.loops < 0 {
        // Infinite: no completion boundary to schedule against.
        return None;
    }
    let elapsed_in_loop = node.elapsed.rem_euclid(node.duration);
    Some((node.duration - elapsed_in_loop).max(0.0))
}

#[derive(Debug, Clone)]
pub(crate) struct BehaviorRunState {
    pub node: TimelineNode,
    pub context: TimelineContext,
    pub to_value: QmlValue,
}

#[derive(Debug, Clone)]
struct ModelSpec {
    index: usize,
    model_data: QmlValue,
    roles: BTreeMap<String, QmlValue>,
}

/// Cumulative document/component load counters for startup profiling and
/// regression tests. Counters are deterministic for a given tree and engine.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QmlLoadStats {
    /// QML documents actually parsed with `qml_syntax`.
    pub parsed_documents: u64,
    /// Documents parsed by parallel preloading before being requested.
    pub preloaded_documents: u64,
    /// Parsed-document template hits served without parsing or disk reads.
    pub parse_cache_hits: u64,
    /// Source files read from disk (cache hits and misses).
    pub files_read: u64,
    /// Import directories scanned for singleton declarations.
    pub singleton_dir_scans: u64,
    /// Singleton component candidates discovered in scanned directories.
    pub singleton_candidates: u64,
    /// Singleton components newly instantiated.
    pub singleton_instances: u64,
    /// File-based component instances created (including singletons).
    pub component_instances: u64,
    /// JavaScript module templates parsed from source.
    pub script_templates_parsed: u64,
    /// Binding evaluations performed during flush.
    pub binding_evaluations: u64,
}

/// Headless QML runtime.
pub struct Engine {
    pub(crate) config: EngineConfig,
    pub(crate) objects: FastMap<ObjectId, QmlObject>,
    pub(crate) next_object_id: u64,
    pub(crate) types: TypeRegistry,
    pub(crate) root: Option<ObjectId>,
    pub(crate) scopes: FastMap<ScopeId, ScopeData>,
    pub(crate) next_scope_id: u64,
    pub(crate) bindings: FastMap<BindingId, Binding>,
    pub(crate) next_binding_id: u64,
    pub(crate) target_bindings: FastMap<PropertyId, BindingId>,
    pub(crate) reverse_deps: FastMap<PropertyId, Vec<BindingId>>,
    pub(crate) dirty: VecDeque<BindingId>,
    pub(crate) dirty_set: HashSet<BindingId>,
    pub(crate) pending_signals: VecDeque<PendingSignal>,
    pub(crate) pending_completions: VecDeque<ObjectId>,
    pub(crate) js: Option<Box<dyn JsEngine>>,
    pub(crate) js_reentry: Option<Box<dyn JsEngine>>,
    pub(crate) signal_depth: u32,
    pub(crate) flush_hooks_enabled: bool,
    /// Set by native hooks (async IO/stream parsers) when more work is queued
    /// and the host should wake immediately on its next loop iteration.
    pub(crate) immediate_wakeup: bool,
    pub(crate) frame_dirty: bool,
    pub(crate) frame_revision: u64,
    /// Monotonic counter bumped once per distinct visual-change site (see
    /// [`Engine::note_object_dirty`]); never reset by reads.
    pub(crate) change_stamp: u64,
    /// Latest change stamp per object, recorded only for objects that
    /// changed (or had a descendant change). Absence means "no recorded
    /// change" — hosts compare [`Engine::subtree_stamp`] values instead of
    /// scanning the whole tree.
    pub(crate) object_change_stamp: FastMap<ObjectId, u64>,
    /// `(object, global_stamp_at_last_video_scan)`-style checkpoints are
    /// unnecessary: the video/media slot index below is maintained
    /// incrementally on every property write.
    pub(crate) video_slot_objects: FastMap<u64, Vec<ObjectId>>,
    /// Object -> slot reverse index so stale slot entries can be dropped
    /// when the property is rewritten or the object is destroyed.
    pub(crate) object_video_slot: FastMap<ObjectId, u64>,
    pub(crate) in_binding_eval: bool,
    pub(crate) connection_objects: Vec<ObjectId>,
    pub(crate) connection_index: FastMap<ObjectId, Vec<ObjectId>>,
    pub(crate) connection_index_dirty: bool,
    pub(crate) signal_connections: Vec<SignalConnection>,
    /// Lazily rebuilt index `(object, signal) -> indices into
    /// `signal_connections``, preserving registration order. Invalidated
    /// (cleared) on every mutation of the connections list.
    pub(crate) signal_connection_index: FastMap<(ObjectId, String), Vec<usize>>,
    /// Cache of identifier resolutions for the *current* binding scope
    /// object: `name -> PropertyId` for names that resolved to a property
    /// on the scope chain, plus `name -> ObjectId` for id-scope hits.
    /// Cleared whenever the scope object changes (entering/leaving a
    /// binding or handler) and on object destruction, so cached entries
    /// can never go stale.
    pub(crate) ident_resolution_cache: FastMap<String, IdentResolution>,
    pub(crate) ident_cache_scope: Option<ObjectId>,
    pub(crate) scope_stack: Vec<ObjectId>,
    pub(crate) dep_recorder: Option<Vec<PropertyId>>,
    /// Reusable backing buffer for dep_recorder (avoids a Vec alloc per eval).
    pub(crate) dep_recorder_scratch: Vec<PropertyId>,
    pub(crate) diagnostics: Vec<Diagnostic>,
    pub(crate) clock_ms: f64,
    pub(crate) timer_elapsed: FastMap<ObjectId, f64>,
    pub(crate) animations: FastMap<ObjectId, TimelineNode>,
    pub(crate) script_sources: FastMap<ObjectId, String>,
    pub(crate) frame_elapsed: FastMap<ObjectId, f64>,
    pub(crate) load_txn: Option<LoadTxn>,
    pub(crate) shell_root: Option<PathBuf>,
    pub(crate) scope_imports: FastMap<ScopeId, ImportContext>,
    pub(crate) singletons: FastMap<PathBuf, ObjectId>,
    pub(crate) library_scripts: FastMap<PathBuf, ObjectId>,
    pub(crate) script_templates: FastMap<PathBuf, Rc<crate::loader::ScriptTemplate>>,
    pub(crate) loading_singletons: HashSet<PathBuf>,
    pub(crate) parsed_documents: FastMap<PathBuf, crate::loader::ParsedDocumentCache>,
    pub(crate) singleton_candidates: FastMap<PathBuf, Rc<Vec<(String, PathBuf)>>>,
    pub(crate) dir_components: FastMap<PathBuf, crate::loader::DirComponentCache>,
    pub(crate) canonical_paths: FastMap<PathBuf, PathBuf>,
    pub(crate) load_stats: QmlLoadStats,
    pub(crate) model_rows: FastMap<ObjectId, Vec<BTreeMap<String, QmlValue>>>,
    pub(crate) list_model_roles: FastMap<ObjectId, Vec<String>>,
    pub(crate) container_instances: FastMap<ObjectId, Vec<ObjectId>>,
    pub(crate) container_component: FastMap<ObjectId, Option<ObjectId>>,
    pub(crate) container_roles: FastMap<ObjectId, Vec<String>>,
    pub(crate) view_header_instances: FastMap<ObjectId, Option<ObjectId>>,
    pub(crate) view_footer_instances: FastMap<ObjectId, Option<ObjectId>>,
    pub(crate) view_section_instances: FastMap<ObjectId, Vec<ObjectId>>,
    pub(crate) view_syncing: HashSet<ObjectId>,
    pub(crate) loader_items: FastMap<ObjectId, Option<ObjectId>>,
    pub(crate) pending_containers: VecDeque<ObjectId>,
    pub(crate) pending_container_set: HashSet<ObjectId>,
    pub(crate) aliases: FastMap<PropertyId, String>,
    pub(crate) alias_depth: std::cell::Cell<u32>,
    pub(crate) alias_targets: FastMap<PropertyId, AliasTarget>,
    pub(crate) reverse_aliases: FastMap<PropertyId, Vec<PropertyId>>,
    pub(crate) behaviors: FastMap<PropertyId, ObjectId>,
    pub(crate) behaviors_running: FastMap<PropertyId, BehaviorRunState>,
    pub(crate) behavior_bypass: bool,
    pub(crate) suppress_behaviors: bool,
    pub(crate) owner_states: FastMap<ObjectId, crate::states::OwnerState>,
    pub(crate) active_state_transitions: Vec<crate::states::ActiveStateTransition>,
    pub(crate) state_sync_needed: bool,
    pub(crate) state_reapply_needed: HashSet<ObjectId>,
    pub(crate) active_focus: Option<ObjectId>,
    pub(crate) clipboard_text: String,
    pub(crate) text_input_internal: HashSet<ObjectId>,
    pub(crate) text_input_focus_was_active: HashSet<ObjectId>,
    pub(crate) focus_updating: bool,
    pub(crate) key_event_object: Option<ObjectId>,
    pub(crate) input_state: crate::input::InputState,
    pub(crate) timer_on_start_fired: HashSet<ObjectId>,
    pub(crate) group_objects: FastMap<(ObjectId, String), ObjectId>,
    pub(crate) group_owners: FastMap<ObjectId, ObjectId>,
    pub(crate) animation_groups: FastMap<ObjectId, TimelineNode>,
    pub(crate) layout_active: bool,
    pub(crate) geometry_active: bool,
    pub(crate) geometry_dirty: bool,
    pub(crate) pending_destroy: VecDeque<ObjectId>,
    pub(crate) globals: FastMap<String, QmlValue>,
    pub(crate) native_methods: FastMap<(ObjectId, String), NativeMethod>,
    pub(crate) native_property_listeners: FastMap<(ObjectId, String), Vec<NativePropertyListener>>,
    pub(crate) native_factories: FastMap<String, Vec<NativeFactory>>,
    pub(crate) native_functions: FastMap<String, NativeFunction>,
    pub(crate) binding_scope_override: Option<(ObjectId, ScopeId)>,
    pub(crate) qml_cache: Option<QmlDiskCache>,
    pub(crate) async_budget: usize,
    pub(crate) async_jobs: FastMap<ObjectId, crate::async_loader::AsyncLoaderJob>,
    pub(crate) async_order: VecDeque<ObjectId>,
    pub(crate) async_queued: HashSet<ObjectId>,
    pub(crate) native_object_destroy_hooks: FastMap<ObjectId, Vec<NativeDestroyHook>>,
    pub(crate) native_destroy_hooks: Vec<NativeGlobalDestroyHook>,
    pub(crate) native_signal_hooks: Vec<NativeSignalHook>,
    pub(crate) native_flush_hooks: Vec<NativeFlushHook>,
}

impl Default for Engine {
    fn default() -> Self {
        Self::new()
    }
}

impl Engine {
    /// Create a strict engine with the built-in `MiniJs` evaluator.
    pub fn new() -> Self {
        Self::with_config(EngineConfig::default())
    }

    /// Create a lenient engine: unknown types become generic objects and
    /// unknown assignments become dynamic properties (diagnostics recorded).
    pub fn new_lenient() -> Self {
        Self::with_config(EngineConfig {
            strict: false,
            ..EngineConfig::default()
        })
    }

    pub fn with_config(config: EngineConfig) -> Self {
        Self::with_js_engine(config, Box::new(MiniJs::new()))
    }

    /// Create an engine with a custom script evaluator (e.g. a QuickJS bridge
    /// in a future milestone).
    pub fn with_js_engine(config: EngineConfig, js: Box<dyn JsEngine>) -> Self {
        let options = format!("strict={}", config.strict);
        let qml_cache = QmlDiskCache::from_config(config.qml_cache.clone(), options);
        let async_budget = config.async_budget;
        Self {
            config,
            objects: FastMap::default(),
            next_object_id: 1,
            types: TypeRegistry::with_builtins(),
            root: None,
            scopes: FastMap::default(),
            next_scope_id: 1,
            bindings: FastMap::default(),
            next_binding_id: 1,
            target_bindings: FastMap::default(),
            reverse_deps: FastMap::default(),
            dirty: VecDeque::new(),
            dirty_set: HashSet::new(),
            pending_signals: VecDeque::new(),
            pending_completions: VecDeque::new(),
            js: Some(js),
            js_reentry: None,
            signal_depth: 0,
            flush_hooks_enabled: true,
            immediate_wakeup: false,
            frame_dirty: true,
            frame_revision: 0,
            change_stamp: 0,
            object_change_stamp: FastMap::default(),
            video_slot_objects: FastMap::default(),
            object_video_slot: FastMap::default(),
            in_binding_eval: false,
            connection_objects: Vec::new(),
            connection_index: FastMap::default(),
            connection_index_dirty: true,
            signal_connections: Vec::new(),
            signal_connection_index: FastMap::default(),
            ident_resolution_cache: FastMap::default(),
            ident_cache_scope: None,
            scope_stack: Vec::new(),
            dep_recorder: None,
            dep_recorder_scratch: Vec::new(),
            diagnostics: Vec::new(),
            clock_ms: 0.0,
            timer_elapsed: FastMap::default(),
            animations: FastMap::default(),
            script_sources: FastMap::default(),
            frame_elapsed: FastMap::default(),
            load_txn: None,
            shell_root: None,
            scope_imports: FastMap::default(),
            singletons: FastMap::default(),
            library_scripts: FastMap::default(),
            script_templates: FastMap::default(),
            loading_singletons: HashSet::new(),
            parsed_documents: FastMap::default(),
            singleton_candidates: FastMap::default(),
            dir_components: FastMap::default(),
            canonical_paths: FastMap::default(),
            load_stats: QmlLoadStats::default(),
            model_rows: FastMap::default(),
            list_model_roles: FastMap::default(),
            container_instances: FastMap::default(),
            container_component: FastMap::default(),
            container_roles: FastMap::default(),
            view_header_instances: FastMap::default(),
            view_footer_instances: FastMap::default(),
            view_section_instances: FastMap::default(),
            view_syncing: HashSet::new(),
            loader_items: FastMap::default(),
            pending_containers: VecDeque::new(),
            pending_container_set: HashSet::new(),
            aliases: FastMap::default(),
            alias_depth: std::cell::Cell::new(0),
            alias_targets: FastMap::default(),
            reverse_aliases: FastMap::default(),
            behaviors: FastMap::default(),
            behaviors_running: FastMap::default(),
            behavior_bypass: false,
            suppress_behaviors: false,
            owner_states: FastMap::default(),
            active_state_transitions: Vec::new(),
            state_sync_needed: false,
            state_reapply_needed: HashSet::new(),
            active_focus: None,
            clipboard_text: String::new(),
            text_input_internal: HashSet::new(),
            text_input_focus_was_active: HashSet::new(),
            focus_updating: false,
            key_event_object: None,
            input_state: crate::input::InputState::default(),
            timer_on_start_fired: HashSet::new(),
            group_objects: FastMap::default(),
            group_owners: FastMap::default(),
            animation_groups: FastMap::default(),
            layout_active: false,
            geometry_active: false,
            geometry_dirty: true,
            pending_destroy: VecDeque::new(),
            globals: FastMap::default(),
            native_methods: FastMap::default(),
            native_property_listeners: FastMap::default(),
            native_factories: FastMap::default(),
            native_functions: FastMap::default(),
            binding_scope_override: None,
            qml_cache,
            async_budget,
            async_jobs: FastMap::default(),
            async_order: VecDeque::new(),
            async_queued: HashSet::new(),
            native_object_destroy_hooks: FastMap::default(),
            native_destroy_hooks: Vec::new(),
            native_signal_hooks: Vec::new(),
            native_flush_hooks: Vec::new(),
        }
    }

    pub fn config(&self) -> &EngineConfig {
        &self.config
    }

    /// Cumulative parse/singleton/component/binding counters since engine
    /// creation (or the last call to [`Engine::reset_load_stats`]).
    pub fn load_stats(&self) -> &QmlLoadStats {
        &self.load_stats
    }

    /// Reset startup/load counters without changing loaded state.
    pub fn reset_load_stats(&mut self) {
        self.load_stats = QmlLoadStats::default();
    }

    /// Current per-flush/tick work-unit budget for asynchronous loaders.
    pub fn async_budget(&self) -> usize {
        self.async_budget
    }

    /// Set the per-flush/tick work-unit budget for asynchronous loaders.
    /// A budget of zero pauses async loading until raised again.
    pub fn set_async_budget(&mut self, budget: usize) {
        self.async_budget = budget;
    }

    /// Enable or suspend native flush hooks (for example `Process` polling
    /// during initial QML loading). Suspending lets the shell map/render its
    /// first frame before bulk process output is consumed.
    pub fn set_flush_hooks_enabled(&mut self, enabled: bool) {
        self.flush_hooks_enabled = enabled;
    }

    /// Ask hosts to schedule an immediate wakeup (used by bounded async stream
    /// parsing so large outputs are processed in time-sliced batches instead
    /// of blocking a single flush).
    pub fn set_immediate_wakeup(&mut self, value: bool) {
        self.immediate_wakeup = value;
    }

    pub fn immediate_wakeup(&self) -> bool {
        self.immediate_wakeup
    }

    /// Consume the visual-dirty flag. The live host uses this to avoid
    /// rebuilding and presenting every window on idle frames.
    pub fn take_frame_dirty(&mut self) -> bool {
        std::mem::replace(&mut self.frame_dirty, false)
    }

    /// Mark the visual state dirty and advance the monotonic frame revision.
    /// Hosts compare revisions to decide whether a cached per-window scene
    /// is still current without consuming the dirty flag.
    ///
    /// A global mark also advances the change stamp and records it against
    /// **every** object: the change is not attributable to one subtree, so
    /// every window must consider itself stale. Per-object changes use
    /// [`Engine::note_object_dirty`] instead, which keeps other windows'
    /// subtree stamps untouched.
    pub fn mark_frame_dirty(&mut self) {
        self.frame_dirty = true;
        self.frame_revision = self.frame_revision.wrapping_add(1);
        self.change_stamp = self.change_stamp.wrapping_add(1).max(1);
        let stamp = self.change_stamp;
        for id in self.objects.keys() {
            self.object_change_stamp.insert(*id, stamp);
        }
        // Windows created after this mark have no entry and therefore read
        // as stamp 0, which never equals a presented stamp (>0): stale, as
        // required.
    }

    /// Record that `object` (and therefore every ancestor subtree) changed
    /// visually, without dirtying unrelated subtrees. The global frame
    /// revision still advances so legacy global consumers stay correct.
    pub(crate) fn note_object_dirty(&mut self, object: ObjectId) {
        self.frame_dirty = true;
        self.frame_revision = self.frame_revision.wrapping_add(1);
        self.change_stamp = self.change_stamp.wrapping_add(1).max(1);
        let stamp = self.change_stamp;
        let mut current = Some(object);
        let mut guard = 0usize;
        while let Some(id) = current {
            self.object_change_stamp.insert(id, stamp);
            current = self.objects.get(&id).and_then(|obj| obj.parent);
            guard += 1;
            if guard > 4096 {
                break;
            }
        }
    }

    /// Latest change stamp recorded for `object` or any descendant (0 when
    /// nothing in the subtree ever changed). Computed by walking the
    /// subtree; hosts cache the result per window between frames.
    pub fn subtree_stamp(&self, object: ObjectId) -> u64 {
        let mut best = self.object_change_stamp.get(&object).copied().unwrap_or(0);
        let mut stack: Vec<ObjectId> = vec![object];
        let mut guard = 0usize;
        while let Some(id) = stack.pop() {
            guard += 1;
            if guard > 1_000_000 {
                break;
            }
            if let Some(&stamp) = self.object_change_stamp.get(&id) {
                if stamp > best {
                    best = stamp;
                }
            }
            if let Some(obj) = self.objects.get(&id) {
                stack.extend(obj.children.iter().copied());
            }
        }
        best
    }

    /// Change stamp for a shell window subtree: the greatest stamp among
    /// the window object and all its descendants. Hosts fold live video
    /// registry stamps in separately (the registry lives outside the
    /// engine); see `ShellRuntime::window_revision`.
    pub fn window_stamp(&self, window: ObjectId) -> u64 {
        self.subtree_stamp(window)
    }

    /// Record a host-side video frame publication against its QML object:
    /// bumps the object's subtree stamps exactly like a property change.
    pub fn note_video_dirty(&mut self, object: ObjectId) {
        self.note_object_dirty(object);
    }

    /// Objects currently holding the `__kaniFrameSlot` marker, via the
    /// incrementally maintained index (no full object scan).
    pub fn video_slot_objects(&self, slot: u64) -> Vec<ObjectId> {
        self.video_slot_objects
            .get(&slot)
            .cloned()
            .unwrap_or_default()
    }

    /// All `(object, slot)` pairs with a live frame slot, from the index.
    pub fn video_frame_objects(&self) -> Vec<(ObjectId, u64)> {
        self.object_video_slot
            .iter()
            .map(|(object, slot)| (*object, *slot))
            .collect()
    }

    /// Maintain the video-slot index after a property write of `name`.
    fn index_video_slot_write(&mut self, object: ObjectId, name: &str, value: &QmlValue) {
        if name != "__kaniFrameSlot" {
            return;
        }
        let new_slot = value
            .as_f64()
            .filter(|v| v.is_finite() && *v > 0.0)
            .map(|v| v.round() as u64)
            .filter(|s| *s != 0);
        if let Some(old) = self.object_video_slot.remove(&object) {
            if Some(old) != new_slot {
                if let Some(list) = self.video_slot_objects.get_mut(&old) {
                    list.retain(|id| *id != object);
                    if list.is_empty() {
                        self.video_slot_objects.remove(&old);
                    }
                }
            }
        }
        if let Some(slot) = new_slot {
            self.object_video_slot.insert(object, slot);
            let list = self.video_slot_objects.entry(slot).or_default();
            if !list.contains(&object) {
                list.push(object);
            }
        }
    }

    /// Drop `object` from the video-slot index (destruction).
    fn remove_video_slot_index(&mut self, object: ObjectId) {
        if let Some(slot) = self.object_video_slot.remove(&object) {
            if let Some(list) = self.video_slot_objects.get_mut(&slot) {
                list.retain(|id| *id != object);
                if list.is_empty() {
                    self.video_slot_objects.remove(&slot);
                }
            }
        }
    }

    /// Fast boolean property read that avoids `get_property` cloning and
    /// dynamic-property fallbacks on the hot animation-scan path.
    pub(crate) fn fast_bool_property(&self, object: ObjectId, name: &str) -> bool {
        let Some(obj) = self.objects.get(&object) else {
            return false;
        };
        if let Some(index) = obj.property_index.get(name) {
            // `read_property_raw` resolves aliases/computed props; fall back
            // to the stored value when there is no alias indirection.
            let pid = PropertyId {
                object,
                index: *index,
            };
            if self.aliases.contains_key(&pid) || self.alias_targets.contains_key(&pid) {
                return self
                    .read_property_raw(pid)
                    .map(|v| v.is_truthy())
                    .unwrap_or(false);
            }
            if let Some(value) = obj.dynamic_properties.get(name) {
                return value.is_truthy();
            }
            return obj.properties[*index as usize].value.is_truthy();
        }
        obj.dynamic_properties
            .get(name)
            .map(|value| value.is_truthy())
            .unwrap_or(false)
    }

    /// Fast numeric property read (same contract as
    /// [`Engine::fast_bool_property`]).
    pub(crate) fn fast_number_property(&self, object: ObjectId, name: &str) -> Option<f64> {
        let obj = self.objects.get(&object)?;
        let index = *obj.property_index.get(name)?;
        let pid = PropertyId { object, index };
        if self.aliases.contains_key(&pid) || self.alias_targets.contains_key(&pid) {
            return self.read_property_raw(pid).and_then(|v| v.as_f64());
        }
        if let Some(value) = obj.dynamic_properties.get(name) {
            return value.as_f64();
        }
        obj.properties[index as usize].value.as_f64()
    }

    /// Peek at the visual-dirty flag without consuming it.
    pub fn is_frame_dirty(&self) -> bool {
        self.frame_dirty
    }

    /// Monotonic counter bumped whenever the visual state is marked dirty
    /// (property changes, signals, timers, animations, object churn).
    /// Stable across idle ticks/flushes that change nothing.
    pub fn frame_revision(&self) -> u64 {
        self.frame_revision
    }

    /// Whether time-driven work needs regular ticks right now: a running
    /// (non-paused) property/frame animation, animation group, behavior,
    /// state transition, flicker inertia or pending async loader job.
    /// When false and no timer is due soon, hosts may block on events
    /// instead of ticking at display rate.
    pub fn animations_active(&self) -> bool {
        if !self.async_jobs.is_empty() {
            return true;
        }
        if self.input_state.flick_inertia.is_some() {
            return true;
        }
        if !self.behaviors_running.is_empty() || !self.active_state_transitions.is_empty() {
            return true;
        }
        for animation in self.animations.keys() {
            if self.fast_bool_property(*animation, "running")
                && !self.fast_bool_property(*animation, "paused")
            {
                return true;
            }
        }
        for group in self.animation_groups.keys() {
            if self.fast_bool_property(*group, "running")
                && !self.fast_bool_property(*group, "paused")
            {
                return true;
            }
        }
        self.objects.values().any(|obj| {
            obj.builtin == BuiltinKind::Animation
                && obj.type_name == "FrameAnimation"
                && !obj.destroyed
                && self.fast_bool_property(obj.id, "running")
                && !self.fast_bool_property(obj.id, "paused")
        })
    }

    /// Milliseconds until the next frame the engine actually needs to
    /// produce: the earliest of (running timer deadlines, running behavior
    /// / transition / animation-group progress points, FrameAnimation
    /// `frameTime` boundaries). Returns `None` when nothing is scheduled
    /// (hosts may block indefinitely). Unlike
    /// [`Engine::animations_active`], an infinite animation does **not**
    /// force a zero deadline: its next meaningful step comes from the
    /// durations of the running timelines, so a 2s looping animation does
    /// not wake the host every 16ms — only the window it animates needs
    /// presents at its own cadence, driven by the host's frame pacing once
    /// a dirty revision appears.
    ///
    /// This complements `next_timer_deadline_ms`: timers are included here
    /// too, so hosts can use this single value for wait sizing.
    pub fn next_frame_deadline_ms(&self) -> Option<f64> {
        let mut earliest: Option<f64> = None;
        let consider = |value: f64, earliest: &mut Option<f64>| {
            if value.is_finite() && value >= 0.0 {
                *earliest = Some(match *earliest {
                    Some(current) => current.min(value),
                    None => value,
                });
            }
        };
        if self.immediate_wakeup {
            consider(0.0, &mut earliest);
        }
        if let Some(timer) = self.next_timer_deadline_ms() {
            consider(timer, &mut earliest);
        }
        // Animations/groups/behaviors advance on the engine tick clock; the
        // remaining time on the longest-running timeline gives the next
        // point where a frame can change. Infinite timelines never end, so
        // they contribute no deadline of their own — hosts still tick them
        // via frame callbacks / their own pacing when their window is dirty.
        for node in self.animations.values() {
            if let Some(deadline) = timeline_remaining_ms(node) {
                consider(deadline, &mut earliest);
            }
        }
        for node in self.animation_groups.values() {
            if let Some(deadline) = timeline_remaining_ms(node) {
                consider(deadline, &mut earliest);
            }
        }
        for run in self.behaviors_running.values() {
            if let Some(deadline) = timeline_remaining_ms(&run.node) {
                consider(deadline, &mut earliest);
            }
        }
        for transition in &self.active_state_transitions {
            for run in &transition.runs {
                consider((run.duration - run.elapsed).max(0.0), &mut earliest);
            }
        }
        if self.input_state.flick_inertia.is_some() {
            // Inertia decays continuously; pace at frame rate while active.
            consider(0.0, &mut earliest);
        }
        if !self.async_jobs.is_empty() {
            consider(0.0, &mut earliest);
        }
        // FrameAnimations fire per `frameTime`; schedule at that boundary.
        for obj in self.objects.values() {
            if obj.builtin == BuiltinKind::Animation
                && obj.type_name == "FrameAnimation"
                && !obj.destroyed
                && self.fast_bool_property(obj.id, "running")
                && !self.fast_bool_property(obj.id, "paused")
            {
                let frame_time = self
                    .fast_number_property(obj.id, "frameTime")
                    .filter(|v| v.is_finite() && *v > 0.0)
                    .unwrap_or(16.0);
                let elapsed = self.frame_elapsed.get(&obj.id).copied().unwrap_or(0.0);
                let remaining = (frame_time - elapsed.rem_euclid(frame_time)).max(0.0);
                consider(remaining, &mut earliest);
            }
        }
        earliest
    }

    /// Milliseconds until the earliest running timer fires, or `None` when
    /// no running, unpaused timer exists. Hosts use this to size blocking
    /// waits so timer-driven UI stays on schedule without busy ticking.
    pub fn next_timer_deadline_ms(&self) -> Option<f64> {
        let mut earliest: Option<f64> = None;
        for obj in self.objects.values() {
            if obj.builtin != BuiltinKind::Timer || obj.destroyed {
                continue;
            }
            if !self.read_bool_property(obj.id, "running")
                || self.read_bool_property(obj.id, "paused")
            {
                continue;
            }
            let interval = self
                .get_property(obj.id, "interval")
                .ok()
                .and_then(|value| value.as_f64())
                .unwrap_or(1000.0)
                .max(1.0);
            let elapsed = self
                .timer_elapsed
                .get(&obj.id)
                .copied()
                .unwrap_or(0.0)
                .max(0.0);
            let remaining = (interval - elapsed).max(0.0);
            earliest = Some(match earliest {
                Some(current) => current.min(remaining),
                None => remaining,
            });
        }
        earliest
    }

    /// Registry of QML types. Custom types can be registered with
    /// [`Engine::register_type`].
    pub fn types(&self) -> &TypeRegistry {
        &self.types
    }

    pub fn register_type(&mut self, metadata: TypeMetadata) {
        self.types.register(metadata);
    }

    /// Install an object as a global singleton identifier (for example
    /// `Quickshell`) visible from every component scope and JS evaluation.
    pub fn install_singleton(&mut self, name: impl Into<String>, object: ObjectId) {
        self.globals.insert(name.into(), QmlValue::Object(object));
    }

    /// Install a constant/map value as a global identifier (for example an
    /// enum namespace such as `WlrLayer` or `NotificationUrgency`).
    pub fn install_global_value(&mut self, name: impl Into<String>, value: QmlValue) {
        self.globals.insert(name.into(), value);
    }

    /// Read a global value installed with [`Engine::install_singleton`] or
    /// [`Engine::install_global_value`].
    pub fn global_value(&self, name: &str) -> Option<QmlValue> {
        self.globals.get(name).cloned()
    }

    /// Register a native function callable as an unqualified JS function.
    pub fn install_native_function<F>(&mut self, name: impl Into<String>, handler: F)
    where
        F: FnMut(&mut Engine, &[QmlValue]) -> Result<QmlValue, JsError> + 'static,
    {
        self.native_functions
            .insert(name.into(), Rc::new(RefCell::new(handler)));
    }

    /// Create a native object in the arena, initialized from its registered
    /// type metadata (or an empty generic object when the type is unknown).
    pub fn create_object(
        &mut self,
        type_name: impl Into<String>,
        parent: Option<ObjectId>,
    ) -> ObjectId {
        let type_name = type_name.into();
        let metadata = self
            .types
            .get(&type_name)
            .cloned()
            .unwrap_or_else(|| TypeMetadata::new(type_name.clone()));
        let scope = parent
            .and_then(|parent| self.objects.get(&parent).map(|obj| obj.scope))
            .unwrap_or(ScopeId(0));
        let scope_object = parent.unwrap_or(ObjectId(0));
        let id = self.allocate_object_id();
        let mut object =
            QmlObject::new(id, type_name.clone(), metadata.builtin, scope, scope_object);
        object.default_property = metadata.default_property.clone();
        for meta in &metadata.properties {
            if !object.has_property(&meta.name) {
                object.add_property(
                    meta.name.clone(),
                    meta.kind,
                    meta.default.clone(),
                    meta.readonly,
                    false,
                    None,
                );
            }
        }
        for signal in &metadata.signals {
            object.signals.insert(
                signal.name.clone(),
                SignalDef {
                    name: signal.name.clone(),
                    params: signal.params.clone(),
                },
            );
        }
        self.insert_object(object);
        if let Some(parent) = parent {
            if let Some(child) = self.objects.get_mut(&id) {
                child.parent = Some(parent);
            }
            if let Some(parent_obj) = self.objects.get_mut(&parent) {
                if !parent_obj.children.contains(&id) {
                    parent_obj.children.push(id);
                }
            }
        }
        self.run_native_factories(&type_name, id);
        id
    }

    /// Add a property slot to a native-created object. Returns its id, or
    /// `None` when the object does not exist.
    pub fn add_native_property(
        &mut self,
        object: ObjectId,
        name: impl Into<String>,
        kind: PropertyKind,
        default: QmlValue,
        readonly: bool,
    ) -> Option<PropertyId> {
        let name = name.into();
        if let Some(pid) = self.property_id(object, &name) {
            return Some(pid);
        }
        let obj = self.objects.get_mut(&object)?;
        Some(obj.add_property(name, kind, default, readonly, false, None))
    }

    /// Register a native method handler on an object. The handler runs with
    /// the engine mutably borrowed, so it can update properties, emit signals
    /// and use any state captured in its closure.
    pub fn register_native_method<F>(
        &mut self,
        object: ObjectId,
        name: impl Into<String>,
        handler: F,
    ) where
        F: FnMut(&mut Engine, ObjectId, &[QmlValue]) -> Result<QmlValue, JsError> + 'static,
    {
        self.native_methods
            .insert((object, name.into()), Rc::new(RefCell::new(handler)));
    }

    /// Register a listener invoked after `property` on `object` changes.
    pub fn register_native_property_listener<F>(
        &mut self,
        object: ObjectId,
        property: impl Into<String>,
        listener: F,
    ) where
        F: FnMut(&mut Engine, ObjectId, &str, &QmlValue) + 'static,
    {
        self.native_property_listeners
            .entry((object, property.into()))
            .or_default()
            .push(Rc::new(RefCell::new(listener)));
    }

    /// Register a hook invoked when `object` is destroyed (before the engine
    /// forgets it). Useful for detaching external registries and caches.
    pub fn register_native_destroy_hook<F>(&mut self, object: ObjectId, handler: F)
    where
        F: FnMut(&mut Engine, ObjectId) + 'static,
    {
        self.native_object_destroy_hooks
            .entry(object)
            .or_default()
            .push(Rc::new(RefCell::new(handler)));
    }

    /// Register a hook invoked whenever any object is destroyed.
    pub fn register_native_global_destroy_hook<F>(&mut self, handler: F)
    where
        F: FnMut(&mut Engine, ObjectId) + 'static,
    {
        self.native_destroy_hooks
            .push(Rc::new(RefCell::new(handler)));
    }

    /// Register a hook invoked when a signal is dispatched to handlers.
    pub fn register_native_signal_hook<F>(&mut self, handler: F)
    where
        F: FnMut(&mut Engine, ObjectId, &str, &[QmlValue]) + 'static,
    {
        self.native_signal_hooks
            .push(Rc::new(RefCell::new(handler)));
    }

    /// Register a hook invoked at the end of every `flush()`.
    pub fn register_native_flush_hook<F>(&mut self, handler: F)
    where
        F: FnMut(&mut Engine) + 'static,
    {
        self.native_flush_hooks.push(Rc::new(RefCell::new(handler)));
    }

    /// Register a factory that initializes every object of `type_name` when
    /// it is created (including objects instantiated by delegates/loaders).
    pub fn register_native_factory<F>(&mut self, type_name: impl Into<String>, factory: F)
    where
        F: Fn(&mut Engine, ObjectId) + 'static,
    {
        self.native_factories
            .entry(type_name.into())
            .or_default()
            .push(Rc::new(factory));
    }

    pub(crate) fn run_native_factories(&mut self, type_name: &str, object: ObjectId) {
        let factories = self
            .native_factories
            .get(type_name)
            .cloned()
            .unwrap_or_default();
        for factory in factories {
            factory(self, object);
        }
    }

    /// Look up the synthetic grouped object (`anchors`, `margins`,
    /// `WlrLayershell`, ...) associated with `owner`.
    pub fn group_object(&self, owner: ObjectId, prefix: &str) -> Option<ObjectId> {
        self.group_objects
            .get(&(owner, prefix.to_string()))
            .copied()
    }

    pub fn root(&self) -> Option<ObjectId> {
        self.root
    }

    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }

    pub fn clear_diagnostics(&mut self) {
        self.diagnostics.clear();
    }

    pub fn clock_ms(&self) -> f64 {
        self.clock_ms
    }

    /// Set the shell root used to resolve `root:` imports and component
    /// sources. `load_file` sets it to the entry document directory.
    pub fn set_shell_root(&mut self, path: impl AsRef<Path>) {
        self.shell_root = Some(path.as_ref().to_path_buf());
    }

    pub fn shell_root(&self) -> Option<&Path> {
        self.shell_root.as_deref()
    }

    /// Directory of the QML file that declared the object currently being
    /// evaluated (binding, handler or JS function), falling back to the shell
    /// root. Used by `Qt.resolvedUrl`.
    pub fn current_base_dir(&self) -> Option<PathBuf> {
        let raw_current = self.scope_stack.last().copied()?;
        let current = self
            .group_owners
            .get(&raw_current)
            .copied()
            .unwrap_or(raw_current);
        let scope = self.objects.get(&current)?.scope;
        self.scope_imports
            .get(&scope)
            .and_then(|imports| imports.base_dir.clone())
            .or_else(|| self.shell_root.clone())
    }

    /// Parse and load a QML document, returning its root object id.
    pub fn load_str(&mut self, source: &str) -> Result<ObjectId, LoadError> {
        self.suppress_behaviors = true;
        let result = (|| {
            let document =
                crate::trace::timed("qml_parse", &format!("source_len={}", source.len()), || {
                    parse_str(source)
                })
                .map_err(LoadError::from_syntax)?;
            let objects_before = self.objects.len();
            let root = crate::trace::timed("qml_objects_built", "", || {
                self.load_document_with_dir(&document, None)
            })?;
            if crate::trace::enabled() {
                crate::trace::phase(
                    "qml_objects_built_detail",
                    &format!(
                        "objects={} bindings={}",
                        self.objects.len() - objects_before,
                        self.bindings.len()
                    ),
                );
            }
            crate::trace::timed("qml_flush_initial", "", || self.flush());
            if crate::trace::enabled() {
                let stats = &self.load_stats;
                crate::trace::phase(
                    "qml_load_stats",
                    &format!(
                        "parsed={} cache_hits={} files_read={} components={} singletons={} binding_evals={}",
                        stats.parsed_documents,
                        stats.parse_cache_hits,
                        stats.files_read,
                        stats.component_instances,
                        stats.singleton_instances,
                        stats.binding_evaluations
                    ),
                );
            }
            Ok(root)
        })();
        self.suppress_behaviors = false;
        result
    }

    /// Parse a set of QML files in parallel into the in-memory document
    /// template cache using scoped std threads. Pure parsing only runs on
    /// worker threads and results are committed in sorted path order, so the
    /// cache contents and subsequent load behavior are deterministic. Returns
    /// the number of newly preloaded documents.
    ///
    /// The persistent disk cache is left untouched; when it is enabled this
    /// is a no-op so disk-cache hit/miss accounting and writes are unchanged.
    pub fn preload_qml_files<I, P>(&mut self, paths: I) -> usize
    where
        I: IntoIterator<Item = P>,
        P: AsRef<Path>,
    {
        if self.qml_cache.is_some() {
            return 0;
        }
        let mut unique = std::collections::BTreeSet::new();
        for path in paths {
            let canonical = self.canonical_path(path.as_ref());
            unique.insert(canonical);
        }
        let mut pending: Vec<PathBuf> = Vec::new();
        for canonical in unique {
            let metadata = std::fs::metadata(&canonical).ok();
            let fingerprint = metadata
                .as_ref()
                .map(|meta| (meta.modified().ok(), meta.len()));
            if let Some(cached) = self.parsed_documents.get(&canonical) {
                if fingerprint.is_some()
                    && cached.modified == fingerprint.and_then(|value| value.0)
                    && cached.len == fingerprint.map(|value| value.1).unwrap_or(0)
                {
                    continue;
                }
            }
            pending.push(canonical);
        }
        if pending.is_empty() {
            return 0;
        }
        let parallelism = std::thread::available_parallelism()
            .map(|count| count.get())
            .unwrap_or(1)
            .clamp(1, 8)
            .min(pending.len());
        type PreloadResult = (PathBuf, Option<std::time::SystemTime>, u64, Document);
        let parsed: Vec<PreloadResult> = if parallelism <= 1 {
            pending
                .iter()
                .filter_map(|path| parse_preload_file(path))
                .collect()
        } else {
            let chunk_size = pending.len().div_ceil(parallelism);
            std::thread::scope(|scope| {
                let mut handles = Vec::new();
                for chunk in pending.chunks(chunk_size) {
                    handles.push(scope.spawn(move || {
                        chunk
                            .iter()
                            .filter_map(|path| parse_preload_file(path))
                            .collect::<Vec<PreloadResult>>()
                    }));
                }
                let mut results = Vec::new();
                for handle in handles {
                    if let Ok(chunk_results) = handle.join() {
                        results.extend(chunk_results);
                    }
                }
                results
            })
        };
        let count = parsed.len();
        for (path, modified, len, document) in parsed {
            self.parsed_documents.insert(
                path,
                crate::loader::ParsedDocumentCache {
                    document: Rc::new(document),
                    modified,
                    len,
                },
            );
            self.load_stats.parsed_documents += 1;
            self.load_stats.preloaded_documents += 1;
        }
        count
    }

    fn preload_import_directories(&mut self, document: &Document, base_dir: Option<&Path>) {
        if self.qml_cache.is_some() {
            return;
        }
        let imports = crate::loader::build_import_context(
            &document.imports,
            base_dir.map(Path::to_path_buf),
            self.shell_root.clone(),
        );
        let mut files = Vec::new();
        for (qualifier, dir) in imports.dirs.iter() {
            if qualifier.is_some() {
                continue;
            }
            collect_qml_files(dir, 0, &mut files);
        }
        for path in imports.files.values() {
            files.push(path.clone());
        }
        files.sort();
        files.dedup();
        if !files.is_empty() {
            self.preload_qml_files(files);
        }
    }

    /// Load a QML document from disk.
    pub fn load_file(&mut self, path: impl AsRef<Path>) -> Result<ObjectId, LoadError> {
        self.suppress_behaviors = true;
        let result = (|| {
            let path = path.as_ref();
            let document =
                crate::trace::timed("qml_parse", &format!("path={}", path.display()), || {
                    self.parse_qml_file(path)
                })?;
            let parent = path.parent().map(Path::to_path_buf);
            self.shell_root = parent.clone();
            crate::trace::timed("qml_preload_imports", "", || {
                self.preload_import_directories(&document, parent.as_deref())
            });
            let objects_before = self.objects.len();
            let root = crate::trace::timed("qml_objects_built", "", || {
                self.load_document_with_dir(&document, parent)
            })?;
            if crate::trace::enabled() {
                crate::trace::phase(
                    "qml_objects_built_detail",
                    &format!(
                        "objects={} bindings={}",
                        self.objects.len() - objects_before,
                        self.bindings.len()
                    ),
                );
            }
            crate::trace::timed("qml_flush_initial", "", || self.flush());
            if crate::trace::enabled() {
                let stats = &self.load_stats;
                crate::trace::phase(
                    "qml_load_stats",
                    &format!(
                        "parsed={} preloaded={} cache_hits={} files_read={} components={} singletons={} binding_evals={}",
                        stats.parsed_documents,
                        stats.preloaded_documents,
                        stats.parse_cache_hits,
                        stats.files_read,
                        stats.component_instances,
                        stats.singleton_instances,
                        stats.binding_evaluations
                    ),
                );
            }
            Ok(root)
        })();
        self.suppress_behaviors = false;
        result
    }

    /// Return the canonical form of `path`, memoized for the engine lifetime.
    pub(crate) fn canonical_path(&mut self, path: &Path) -> PathBuf {
        if let Some(cached) = self.canonical_paths.get(path) {
            return cached.clone();
        }
        let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        self.canonical_paths
            .insert(path.to_path_buf(), canonical.clone());
        canonical
    }

    /// Parse a QML file, reusing the engine's in-memory parsed document
    /// template when the file metadata is unchanged. The persistent disk cache
    /// is still consulted on a first load (or after a file change).
    pub(crate) fn parse_qml_file(&mut self, path: &Path) -> Result<Rc<Document>, LoadError> {
        let canonical = self.canonical_path(path);
        let metadata = std::fs::metadata(&canonical).ok();
        let fingerprint = metadata
            .as_ref()
            .map(|meta| (meta.modified().ok(), meta.len()));
        if let Some(cached) = self.parsed_documents.get(&canonical) {
            if fingerprint.is_some()
                && cached.modified == fingerprint.and_then(|value| value.0)
                && cached.len == fingerprint.map(|value| value.1).unwrap_or(0)
            {
                if let Some(cache) = self.qml_cache.as_mut() {
                    cache.record_memory_hit();
                }
                self.load_stats.parse_cache_hits += 1;
                return Ok(Rc::clone(&cached.document));
            }
        }
        self.load_stats.files_read += 1;
        let source = std::fs::read_to_string(&canonical).map_err(|error| LoadError::Io {
            path: path.display().to_string(),
            message: error.to_string(),
        })?;
        if self.qml_cache.is_some() {
            if let Some(cache) = self.qml_cache.as_mut() {
                if let Some(document) = cache.load(path, source.as_bytes()) {
                    let document = Rc::new(document);
                    self.parsed_documents.insert(
                        canonical,
                        crate::loader::ParsedDocumentCache {
                            document: Rc::clone(&document),
                            modified: fingerprint.and_then(|value| value.0),
                            len: fingerprint
                                .map(|value| value.1)
                                .unwrap_or(source.len() as u64),
                        },
                    );
                    return Ok(document);
                }
            }
        }
        let document = parse_str(&source).map_err(LoadError::from_syntax)?;
        self.load_stats.parsed_documents += 1;
        if let Some(cache) = self.qml_cache.as_mut() {
            cache.record_parse();
            cache.store(path, source.as_bytes(), &document);
        }
        let document = Rc::new(document);
        self.parsed_documents.insert(
            canonical,
            crate::loader::ParsedDocumentCache {
                document: Rc::clone(&document),
                modified: fingerprint.and_then(|value| value.0),
                len: fingerprint
                    .map(|value| value.1)
                    .unwrap_or(source.len() as u64),
            },
        );
        Ok(document)
    }

    /// Cache counters, or `None` when the disk cache is disabled.
    pub fn qml_cache_stats(&self) -> Option<QmlCacheStats> {
        self.qml_cache.as_ref().map(|cache| cache.stats().clone())
    }

    /// Directory backing the disk cache, or `None` when disabled.
    pub fn qml_cache_dir(&self) -> Option<&Path> {
        self.qml_cache.as_ref().map(|cache| cache.dir())
    }

    /// Replace the disk cache configuration (e.g. `QmlCacheConfig::at(tmp)` or
    /// `QmlCacheConfig::default()` to disable).
    pub fn set_qml_cache(&mut self, config: QmlCacheConfig) -> bool {
        let options = format!("strict={}", self.config.strict);
        self.qml_cache = QmlDiskCache::from_config(config, options);
        self.qml_cache.is_some()
    }

    /// Validate entries, drop corrupt/outdated/temporary files and enforce
    /// size limits. Returns the number of files removed.
    pub fn cleanup_qml_cache(&mut self) -> u64 {
        self.qml_cache
            .as_mut()
            .map(QmlDiskCache::cleanup)
            .unwrap_or(0)
    }

    // -----------------------------------------------------------------------
    // Aliases, grouped properties, anchors and namespace constants
    // -----------------------------------------------------------------------

    pub(crate) fn resolve_all_aliases(&mut self) {
        let aliases: Vec<PropertyId> = self.aliases.keys().copied().collect();
        for alias in aliases {
            self.ensure_alias_resolved(alias);
        }
    }

    fn find_id_in_subtree(&self, root: ObjectId, name: &str) -> Option<ObjectId> {
        let mut queue = std::collections::VecDeque::new();
        queue.push_back((root, 0usize));
        while let Some((object, depth)) = queue.pop_front() {
            if depth > 256 {
                continue;
            }
            let Some(obj) = self.objects.get(&object) else {
                continue;
            };
            if obj.destroyed {
                continue;
            }
            if obj.id_name.as_deref() == Some(name) {
                return Some(obj.id);
            }
            for child in &obj.children {
                queue.push_back((*child, depth + 1));
            }
        }
        None
    }

    fn resolve_alias_identifier(&self, owner: ObjectId, name: &str) -> Option<ObjectId> {
        if name == "parent" {
            return self.objects.get(&owner).and_then(|obj| obj.parent);
        }
        if name == "this" {
            return Some(owner);
        }
        let mut scope = self.objects.get(&owner).map(|obj| obj.scope);
        while let Some(scope_id) = scope {
            let scope_data = self.scopes.get(&scope_id)?;
            if let Some(object) = scope_data.ids.get(name) {
                return Some(*object);
            }
            scope = scope_data.parent;
        }
        // Component scopes register child ids; if an alias is resolved before
        // the owning scope is fully populated, resolve against the component
        // root's live subtree instead of re-reading a same-named alias.
        let scope_root = self.objects.get(&owner).map(|obj| obj.scope_object);
        let mut current = Some(owner);
        let mut guard = 0;
        while let Some(object) = current {
            if let Some(found) = self.find_id_in_subtree(object, name) {
                return Some(found);
            }
            if Some(object) == scope_root {
                break;
            }
            guard += 1;
            if guard > 256 {
                break;
            }
            current = self.objects.get(&object).and_then(|obj| obj.parent);
        }
        if let Some(pid) = self.property_id(owner, name) {
            if self.aliases.contains_key(&pid) {
                return None;
            }
            if let Some(QmlValue::Object(object)) = self.read_property_raw(pid) {
                return Some(object);
            }
        }
        None
    }

    fn resolve_alias_property_target(
        &self,
        object: ObjectId,
        name: &str,
        alias_pid: Option<PropertyId>,
    ) -> Option<AliasTarget> {
        if let Some(pid) = self.property_id(object, name) {
            if Some(pid) == alias_pid {
                return None;
            }
            return Some(AliasTarget::Property(pid));
        }
        if let Some(property) = SyntheticProperty::from_name(name) {
            return Some(AliasTarget::Synthetic { object, property });
        }
        None
    }

    fn resolve_alias_source(&self, alias_pid: PropertyId) -> Option<AliasTarget> {
        let depth = self.alias_depth.get();
        if depth >= 24 {
            return None;
        }
        self.alias_depth.set(depth + 1);
        let result = (|| {
            let source = self.aliases.get(&alias_pid)?.trim();
            if source.is_empty() {
                return None;
            }
            let segments: Vec<&str> = source
                .split('.')
                .map(str::trim)
                .filter(|segment| !segment.is_empty())
                .collect();
            if segments.is_empty() {
                return None;
            }
            let owner = alias_pid.object;
            if segments.len() == 1 {
                if let Some(object) = self.resolve_alias_identifier(owner, segments[0]) {
                    return Some(AliasTarget::Object(object));
                }
                return self.resolve_alias_property_target(owner, segments[0], Some(alias_pid));
            }
            let mut current = self.resolve_alias_identifier(owner, segments[0])?;
            for segment in &segments[1..segments.len() - 1] {
                let pid = self.property_id(current, segment)?;
                let value = self.read_property_raw(pid)?;
                current = value.as_object()?;
            }
            let target_name = segments[segments.len() - 1];
            self.resolve_alias_property_target(current, target_name, None)
        })();
        self.alias_depth.set(depth);
        result
    }

    /// Current value of the dynamically computed `children`, `data` and
    /// `childrenRect` properties. Explicit non-list `data`/`children`
    /// properties (for example `FileView.data`) are left untouched.
    fn dynamic_common_property(&self, object: ObjectId, name: &str) -> Option<QmlValue> {
        let obj = self.objects.get(&object)?;
        if obj.destroyed {
            return None;
        }
        match name {
            "children" | "data" => {
                let declared = obj.property(name);
                if let Some(property) = declared {
                    let declared_default = property.declared_default();
                    let is_list = property.kind == PropertyKind::List
                        || matches!(declared_default, QmlValue::Array(_));
                    let dynamic_var =
                        matches!(property.kind, PropertyKind::Var | PropertyKind::Variant)
                            && matches!(declared_default, QmlValue::Undefined | QmlValue::Null);
                    if !is_list && !dynamic_var {
                        return None;
                    }
                } else if obj.dynamic_properties.contains_key(name) {
                    return None;
                }
                let children: Vec<QmlValue> = obj
                    .children
                    .iter()
                    .filter(|child| {
                        **child != object
                            && self
                                .objects
                                .get(child)
                                .is_some_and(|child_obj| !child_obj.destroyed)
                    })
                    .map(|child| QmlValue::Object(*child))
                    .collect();
                if !children.is_empty() {
                    return Some(QmlValue::Array(children));
                }
                match declared {
                    Some(property) => {
                        if matches!(property.value, QmlValue::Array(_)) {
                            Some(property.value.clone())
                        } else {
                            None
                        }
                    }
                    None => Some(QmlValue::Array(Vec::new())),
                }
            }
            "childrenRect" => {
                let mut min_x = f64::INFINITY;
                let mut min_y = f64::INFINITY;
                let mut max_x = f64::NEG_INFINITY;
                let mut max_y = f64::NEG_INFINITY;
                let mut any = false;
                for child in &obj.children {
                    if *child == object {
                        continue;
                    }
                    let Some(child_obj) = self.objects.get(child) else {
                        continue;
                    };
                    if child_obj.destroyed {
                        continue;
                    }
                    let number = |name: &str| -> f64 {
                        child_obj
                            .property_index(name)
                            .and_then(|index| {
                                self.read_property_raw(PropertyId {
                                    object: *child,
                                    index,
                                })
                            })
                            .and_then(|value| value.as_f64())
                            .unwrap_or(0.0)
                    };
                    let x = number("x");
                    let y = number("y");
                    let width = number("width");
                    let height = number("height");
                    min_x = min_x.min(x);
                    min_y = min_y.min(y);
                    max_x = max_x.max(x + width);
                    max_y = max_y.max(y + height);
                    any = true;
                }
                let (x, y, width, height) = if any {
                    (
                        min_x,
                        min_y,
                        (max_x - min_x).max(0.0),
                        (max_y - min_y).max(0.0),
                    )
                } else {
                    (0.0, 0.0, 0.0, 0.0)
                };
                let mut rect = BTreeMap::new();
                rect.insert("x".to_string(), QmlValue::Number(x));
                rect.insert("y".to_string(), QmlValue::Number(y));
                rect.insert("width".to_string(), QmlValue::Number(width));
                rect.insert("height".to_string(), QmlValue::Number(height));
                Some(QmlValue::Map(rect))
            }
            _ => None,
        }
    }

    fn read_synthetic_property(
        &self,
        object: ObjectId,
        property: SyntheticProperty,
    ) -> Option<QmlValue> {
        self.dynamic_common_property(object, property.name())
    }

    pub(crate) fn ensure_alias_resolved(&mut self, alias_pid: PropertyId) -> Option<AliasTarget> {
        if let Some(target) = self.alias_targets.get(&alias_pid) {
            return Some(*target);
        }
        let mut target = self.resolve_alias_source(alias_pid)?;
        let mut guard = 0;
        while let AliasTarget::Property(pid) = target {
            if !self.aliases.contains_key(&pid) {
                break;
            }
            guard += 1;
            if guard > 32 {
                break;
            }
            match self
                .alias_targets
                .get(&pid)
                .copied()
                .or_else(|| self.resolve_alias_source(pid))
            {
                Some(next) => target = next,
                None => break,
            }
        }
        self.alias_targets.insert(alias_pid, target);
        if let AliasTarget::Property(target_pid) = target {
            let entry = self.reverse_aliases.entry(target_pid).or_default();
            if !entry.contains(&alias_pid) {
                entry.push(alias_pid);
            }
        }
        Some(target)
    }

    fn read_property_raw(&self, pid: PropertyId) -> Option<QmlValue> {
        let mut current = pid;
        for _ in 0..32 {
            if let Some(target) = self.alias_targets.get(&current).copied() {
                match target {
                    AliasTarget::Property(next) => {
                        current = next;
                        continue;
                    }
                    AliasTarget::Object(object) => return Some(QmlValue::Object(object)),
                    AliasTarget::Synthetic { object, property } => {
                        return self.read_synthetic_property(object, property);
                    }
                }
            }
            if self.aliases.contains_key(&current) {
                if let Some(target) = self.resolve_alias_source(current) {
                    match target {
                        AliasTarget::Property(next) => {
                            current = next;
                            continue;
                        }
                        AliasTarget::Object(object) => return Some(QmlValue::Object(object)),
                        AliasTarget::Synthetic { object, property } => {
                            return self.read_synthetic_property(object, property);
                        }
                    }
                }
            }
            let (_, property) = self.property_info(current)?;
            if let Some(value) = self.dynamic_common_property(current.object, &property.name) {
                return Some(value);
            }
            return Some(property.value.clone());
        }
        None
    }

    /// Object that should receive declarative children of `object`, following
    /// type metadata default properties and user `default property alias`
    /// declarations (for example `contentItem.data` -> `contentItem`).
    pub(crate) fn default_attachment_target(&mut self, object: ObjectId) -> ObjectId {
        let Some(name) = self
            .objects
            .get(&object)
            .and_then(|obj| obj.default_property.clone())
        else {
            return object;
        };
        let Some(pid) = self.property_id(object, &name) else {
            return object;
        };
        if self.aliases.contains_key(&pid) {
            if let Some(target) = self.ensure_alias_resolved(pid) {
                return match target {
                    AliasTarget::Property(target_pid) => target_pid.object,
                    AliasTarget::Object(id) => id,
                    AliasTarget::Synthetic { object, .. } => object,
                };
            }
            return object;
        }
        match self.read_property_raw(pid) {
            Some(QmlValue::Object(id)) if self.objects.contains_key(&id) => id,
            _ => object,
        }
    }

    pub(crate) fn ensure_group(&mut self, owner: ObjectId, prefix: &str) -> ObjectId {
        if let Some(group) = self.group_objects.get(&(owner, prefix.to_string())) {
            return *group;
        }
        let metadata: Rc<TypeMetadata> = if prefix == "anchors" {
            self.types.get_rc("Anchors").unwrap_or_else(|| {
                Rc::new(TypeMetadata::new("Anchors").with_builtin(BuiltinKind::Anchors))
            })
        } else if let Some(metadata) = self.types.get_rc(prefix) {
            metadata
        } else if prefix == "easing" {
            Rc::new(
                TypeMetadata::new("Easing")
                    .with_property("type", PropertyKind::Var, QmlValue::Number(0.0))
                    .with_property("amplitude", PropertyKind::Real, QmlValue::Number(1.0))
                    .with_property("period", PropertyKind::Real, QmlValue::Number(0.4))
                    .with_property("overshoot", PropertyKind::Real, QmlValue::Number(1.70158)),
            )
        } else if prefix == "font" {
            Rc::new(
                TypeMetadata::new("Font")
                    .with_property(
                        "family",
                        PropertyKind::String,
                        QmlValue::String("sans-serif".into()),
                    )
                    .with_property("pixelSize", PropertyKind::Real, QmlValue::Number(16.0))
                    .with_property("pointSize", PropertyKind::Real, QmlValue::Number(-1.0))
                    .with_property("bold", PropertyKind::Bool, QmlValue::Bool(false))
                    .with_property("italic", PropertyKind::Bool, QmlValue::Bool(false))
                    .with_property("weight", PropertyKind::Var, QmlValue::Number(400.0))
                    .with_property("capitalization", PropertyKind::Var, QmlValue::Number(0.0))
                    .with_property("letterSpacing", PropertyKind::Real, QmlValue::Number(0.0))
                    .with_property("wordSpacing", PropertyKind::Real, QmlValue::Number(0.0))
                    .with_property("underline", PropertyKind::Bool, QmlValue::Bool(false))
                    .with_property("strikeout", PropertyKind::Bool, QmlValue::Bool(false))
                    .with_property(
                        "hintingPreference",
                        PropertyKind::Int,
                        QmlValue::Number(0.0),
                    )
                    .with_property("kerning", PropertyKind::Bool, QmlValue::Bool(true))
                    .with_property("preferShaping", PropertyKind::Bool, QmlValue::Bool(true)),
            )
        } else if prefix == "border" {
            Rc::new(
                TypeMetadata::new("Border")
                    .with_property("width", PropertyKind::Real, QmlValue::Number(0.0))
                    .with_property(
                        "color",
                        PropertyKind::String,
                        QmlValue::String("black".into()),
                    ),
            )
        } else {
            Rc::new(TypeMetadata::new(prefix))
        };
        let scope = self
            .objects
            .get(&owner)
            .map(|obj| obj.scope)
            .unwrap_or(ScopeId(0));
        let scope_object = self
            .objects
            .get(&owner)
            .map(|obj| obj.scope_object)
            .unwrap_or(owner);
        let id = self.allocate_object_id();
        let mut group = QmlObject::new(
            id,
            metadata.name.clone(),
            metadata.builtin,
            scope,
            scope_object,
        );
        group.parent = Some(owner);
        for meta in &metadata.properties {
            group.add_property(
                meta.name.clone(),
                meta.kind,
                meta.default.clone(),
                meta.readonly,
                false,
                None,
            );
        }
        for signal in &metadata.signals {
            group.signals.insert(
                signal.name.clone(),
                SignalDef {
                    name: signal.name.clone(),
                    params: signal.params.clone(),
                },
            );
        }
        if prefix == "Keys" {
            for (name, value) in [("BeforeItem", 1.0), ("AfterItem", 2.0)] {
                if !group.has_property(name) {
                    group.add_property(
                        name,
                        PropertyKind::Int,
                        QmlValue::Number(value),
                        true,
                        false,
                        None,
                    );
                }
            }
        }
        self.insert_object(group);
        self.group_objects.insert((owner, prefix.to_string()), id);
        self.group_owners.insert(id, owner);
        if let Some(owner_object) = self.objects.get_mut(&owner) {
            if let Some(index) = owner_object.property_index(prefix) {
                if let Some(property) = owner_object.properties.get_mut(index as usize) {
                    property.value = QmlValue::Object(id);
                }
            } else if !owner_object.dynamic_properties.contains_key(prefix) {
                owner_object
                    .dynamic_properties
                    .insert(prefix.to_string(), QmlValue::Object(id));
            }
        }
        id
    }

    fn update_anchor_chain(&mut self, _object: ObjectId, apply_self: bool) {
        if self.geometry_active {
            return;
        }
        let _ = apply_self;
        self.geometry_dirty = true;
    }

    fn read_animation_easing(&self, animation: ObjectId) -> EasingSpec {
        let mut spec = EasingSpec::default();
        let Some(group) = self
            .group_objects
            .get(&(animation, "easing".to_string()))
            .copied()
        else {
            return spec;
        };
        let Some(obj) = self.objects.get(&group) else {
            return spec;
        };
        if let Some(property) = obj.property("type") {
            match &property.value {
                QmlValue::Number(value) => spec.curve = *value as i32,
                QmlValue::String(name) => spec.curve = easing_curve_from_name(name),
                _ => {}
            }
        }
        spec.amplitude = obj
            .property("amplitude")
            .and_then(|p| p.value.as_f64())
            .unwrap_or(spec.amplitude);
        spec.period = obj
            .property("period")
            .and_then(|p| p.value.as_f64())
            .unwrap_or(spec.period);
        spec.overshoot = obj
            .property("overshoot")
            .and_then(|p| p.value.as_f64())
            .unwrap_or(spec.overshoot);
        spec
    }

    fn animation_duration(&self, animation: ObjectId) -> f64 {
        self.objects
            .get(&animation)
            .and_then(|obj| obj.property("duration"))
            .and_then(|p| p.value.as_f64())
            .filter(|value| *value >= 0.0)
            .unwrap_or(250.0)
    }

    fn start_behavior(
        &mut self,
        property: PropertyId,
        from_value: QmlValue,
        to_value: QmlValue,
    ) -> bool {
        let Some(behavior) = self.behaviors.get(&property).copied() else {
            return false;
        };
        let enabled = self
            .objects
            .get(&behavior)
            .and_then(|obj| obj.property("enabled"))
            .map(|p| p.value.is_truthy())
            .unwrap_or(true);
        if !enabled {
            return false;
        }
        let animation = self.objects.get(&behavior).and_then(|obj| {
            obj.children.iter().copied().find(|child| {
                self.objects.get(child).is_some_and(|child_obj| {
                    matches!(
                        child_obj.builtin,
                        BuiltinKind::Animation | BuiltinKind::AnimationGroup
                    ) && child_obj.type_name != "FrameAnimation"
                })
            })
        });
        let Some(animation) = animation else {
            return false;
        };
        let property_name = self
            .objects
            .get(&property.object)
            .and_then(|obj| obj.properties.get(property.index as usize))
            .map(|prop| prop.name.clone())
            .unwrap_or_default();
        let context = TimelineContext {
            target: Some(property.object),
            property: Some(property_name),
            from_default: Some(from_value),
            to_default: Some(to_value.clone()),
        };
        let node = self.build_behavior_timeline(animation, &context);
        let Some(node) = node else {
            return false;
        };
        if self.timeline_effective_duration(&node) <= 0.0 {
            return false;
        }
        self.behaviors_running.insert(
            property,
            BehaviorRunState {
                node,
                context,
                to_value,
            },
        );
        true
    }

    fn build_behavior_timeline(
        &self,
        animation: ObjectId,
        context: &TimelineContext,
    ) -> Option<TimelineNode> {
        let obj = self.objects.get(&animation)?;
        if obj.builtin == BuiltinKind::AnimationGroup {
            return self.build_group_timeline(animation, context);
        }
        match obj.type_name.as_str() {
            "FrameAnimation" => None,
            "PauseAnimation" => Some(self.build_pause_timeline(animation)),
            "ScriptAction" => Some(self.build_script_timeline(animation)),
            _ => self.build_property_timeline(animation, context),
        }
    }

    fn namespace_value(name: &str) -> Option<QmlValue> {
        let entries: &[(&str, f64)] = match name {
            "Easing" => &[
                ("Linear", 0.0),
                ("InQuad", 1.0),
                ("OutQuad", 2.0),
                ("InOutQuad", 3.0),
                ("InCubic", 4.0),
                ("OutCubic", 5.0),
                ("InOutCubic", 6.0),
                ("InQuart", 7.0),
                ("OutQuart", 8.0),
                ("InOutQuart", 9.0),
                ("InQuint", 10.0),
                ("OutQuint", 11.0),
                ("InOutQuint", 12.0),
                ("InSine", 13.0),
                ("OutSine", 14.0),
                ("InOutSine", 15.0),
                ("InExpo", 16.0),
                ("OutExpo", 17.0),
                ("InOutExpo", 18.0),
                ("InElastic", 19.0),
                ("OutElastic", 20.0),
                ("InOutElastic", 21.0),
                ("InBack", 22.0),
                ("OutBack", 23.0),
                ("InOutBack", 24.0),
            ],
            "Loader" => &[
                ("Null", 0.0),
                ("Ready", 1.0),
                ("Loading", 2.0),
                ("Error", 3.0),
            ],
            "Animation" => &[("Infinite", -1.0), ("Once", 1.0)],
            "RotationAnimation" => &[
                ("Numerical", 0.0),
                ("Shortest", 1.0),
                ("Clockwise", 2.0),
                ("Counterclockwise", 3.0),
            ],
            "ListView" | "GridView" => &[
                ("Vertical", 0.0),
                ("Horizontal", 1.0),
                ("LeftToRight", 0.0),
                ("TopToBottom", 1.0),
                ("FlowLeftToRight", 0.0),
                ("FlowTopToBottom", 1.0),
                ("Beginning", 0.0),
                ("Center", 1.0),
                ("End", 2.0),
                ("Visible", 3.0),
                ("Contain", 4.0),
                ("SnapPosition", 5.0),
                ("NoSnap", 0.0),
                ("SnapToItem", 1.0),
                ("SnapOneItem", 2.0),
                ("NoHighlightRange", 0.0),
                ("ApplyRange", 1.0),
                ("StrictlyEnforceRange", 2.0),
            ],
            "ViewSection" => &[
                ("FullString", 0.0),
                ("FirstCharacter", 1.0),
                ("SectionOnly", 2.0),
            ],
            "Keys" => &[("BeforeItem", 1.0), ("AfterItem", 2.0)],
            "Item" => &[
                ("TopLeft", 0.0),
                ("Top", 1.0),
                ("TopRight", 2.0),
                ("Left", 3.0),
                ("Center", 4.0),
                ("Right", 5.0),
                ("BottomLeft", 6.0),
                ("Bottom", 7.0),
                ("BottomRight", 8.0),
            ],
            "Drag" => &[
                ("XAxis", 1.0),
                ("YAxis", 2.0),
                ("XAndYAxis", 3.0),
                ("Both", 3.0),
            ],
            "TextInput" => &[
                ("Normal", 0.0),
                ("Password", 1.0),
                ("NoEcho", 2.0),
                ("PasswordEchoOnEdit", 3.0),
            ],
            "Text" => &[
                ("ElideNone", 0.0),
                ("ElideRight", 1.0),
                ("ElideLeft", 2.0),
                ("ElideMiddle", 3.0),
            ],
            _ => return None,
        };
        let mut map = BTreeMap::new();
        for (key, value) in entries {
            map.insert((*key).to_string(), QmlValue::Number(*value));
        }
        Some(QmlValue::Map(map))
    }

    fn view_owner_for_object(
        &self,
        object: ObjectId,
    ) -> Option<(ObjectId, Option<usize>, Option<ObjectId>)> {
        crate::profile::inc(&crate::profile::VIEW_OWNER_CALLS);
        let _vo_guard = crate::profile::Guard::start(&crate::profile::VIEW_OWNER_NS);
        let mut cursor = Some(object);
        let mut guard = 0;
        while let Some(current) = cursor {
            guard += 1;
            if guard > 256 {
                break;
            }
            for (view, obj) in &self.objects {
                crate::profile::inc(&crate::profile::VIEW_OWNER_OBJECTS_SCANNED);
                if !matches!(obj.builtin, BuiltinKind::ListView | BuiltinKind::GridView) {
                    continue;
                }
                if let Some(index) = self
                    .container_instances
                    .get(view)
                    .and_then(|items| items.iter().position(|id| *id == current))
                {
                    return Some((*view, Some(index), Some(current)));
                }
                if self
                    .view_section_instances
                    .get(view)
                    .is_some_and(|items| items.contains(&current))
                {
                    return Some((*view, None, Some(current)));
                }
                if self.view_header_instances.get(view).copied().flatten() == Some(current)
                    || self.view_footer_instances.get(view).copied().flatten() == Some(current)
                {
                    return Some((*view, None, Some(current)));
                }
            }
            if let Some(obj) = self.objects.get(&current) {
                if matches!(obj.builtin, BuiltinKind::ListView | BuiltinKind::GridView) {
                    return Some((current, None, None));
                }
                cursor = obj.parent;
            } else {
                break;
            }
        }
        None
    }

    fn attached_namespace_value(&mut self, name: &str, current: ObjectId) -> Option<QmlValue> {
        if !matches!(name, "ListView" | "GridView") {
            return None;
        }
        let mut map = match self.globals.get(name) {
            Some(QmlValue::Map(map)) => map.clone(),
            _ => match Engine::namespace_value(name) {
                Some(QmlValue::Map(map)) => map,
                _ => BTreeMap::new(),
            },
        };
        if let Some((view, delegate_index, matched_object)) = self.view_owner_for_object(current) {
            let mut deps: Vec<PropertyId> = Vec::new();
            if let Some(pid) = self.property_id(view, "currentIndex") {
                deps.push(pid);
            }
            if let Some(pid) = self.property_id(view, "currentSection") {
                deps.push(pid);
            }
            let current_index = self
                .get_property(view, "currentIndex")
                .ok()
                .and_then(|value| value.as_f64())
                .map(|value| value as i64)
                .unwrap_or(-1);
            let is_current = delegate_index.is_some_and(|index| index as i64 == current_index);
            map.insert("isCurrentItem".into(), QmlValue::Bool(is_current));
            map.insert("view".into(), QmlValue::Object(view));
            map.insert("delayRemove".into(), QmlValue::Bool(false));
            let current_section = self
                .get_property(view, "currentSection")
                .ok()
                .map(|value| match value {
                    QmlValue::String(text) => QmlValue::String(text),
                    other => other,
                })
                .unwrap_or(QmlValue::String(String::new()));
            map.insert("currentSection".into(), current_section.clone());
            let delegate = delegate_index
                .and_then(|index| {
                    self.container_instances
                        .get(&view)
                        .and_then(|items| items.get(index).copied())
                })
                .or(matched_object);
            if let Some(delegate) = delegate {
                if let Some(pid) = self.property_id(delegate, "section") {
                    deps.push(pid);
                }
            }
            let section = delegate
                .and_then(|delegate| self.get_property(delegate, "section").ok())
                .unwrap_or(current_section);
            map.insert("section".into(), section);
            map.insert(
                "currentIndex".into(),
                QmlValue::Number(current_index as f64),
            );
            if let Some(index) = delegate_index {
                map.insert("index".into(), QmlValue::Number(index as f64));
            }
            if let Some(recorder) = self.dep_recorder.as_mut() {
                recorder.extend(deps);
            }
        }
        Some(QmlValue::Map(map))
    }

    // -----------------------------------------------------------------------
    // Object and property access
    // -----------------------------------------------------------------------

    pub fn object(&self, id: ObjectId) -> Option<&QmlObject> {
        self.objects.get(&id)
    }

    pub fn object_mut(&mut self, id: ObjectId) -> Option<&mut QmlObject> {
        self.objects.get_mut(&id)
    }

    /// Number of lexical scopes currently retained by the engine.
    pub fn scope_count(&self) -> usize {
        self.scopes.len()
    }

    /// Number of asynchronous loader jobs still queued/loading.
    pub fn pending_async_jobs(&self) -> usize {
        self.async_jobs.len()
    }

    pub fn object_ids(&self) -> Vec<ObjectId> {
        let mut ids: Vec<ObjectId> = self.objects.keys().copied().collect();
        ids.sort();
        ids
    }

    pub fn type_name(&self, id: ObjectId) -> Option<&str> {
        self.objects
            .get(&id)
            .map(|object| object.type_name.as_str())
    }

    pub fn parent(&self, id: ObjectId) -> Option<ObjectId> {
        self.objects.get(&id).and_then(|object| object.parent)
    }

    pub fn children(&self, id: ObjectId) -> &[ObjectId] {
        self.objects
            .get(&id)
            .map(|object| object.children.as_slice())
            .unwrap_or(&[])
    }

    pub fn function_def(&self, object: ObjectId, name: &str) -> Option<&FunctionDef> {
        self.objects
            .get(&object)
            .and_then(|obj| obj.functions.get(name))
    }

    /// All `id` bindings registered across component scopes, in no particular
    /// order. Useful for tests and diagnostics.
    pub fn registered_ids(&self) -> Vec<(String, ObjectId)> {
        let mut ids = Vec::new();
        for scope in self.scopes.values() {
            for (name, object) in &scope.ids {
                ids.push((name.clone(), *object));
            }
        }
        ids.sort_by(|a, b| a.0.cmp(&b.0));
        ids
    }

    pub(crate) fn property_id(&self, object: ObjectId, name: &str) -> Option<PropertyId> {
        let obj = self.objects.get(&object)?;
        let index = obj.property_index(name)?;
        Some(PropertyId { object, index })
    }

    pub(crate) fn property_info(&self, pid: PropertyId) -> Option<(&QmlObject, &Property)> {
        let obj = self.objects.get(&pid.object)?;
        let property = obj.properties.get(pid.index as usize)?;
        Some((obj, property))
    }

    /// Read the raw current value of a property (does not call `flush()`).
    pub fn get_property(&self, object: ObjectId, name: &str) -> Result<QmlValue, RuntimeError> {
        let obj = self
            .objects
            .get(&object)
            .ok_or(RuntimeError::UnknownObject(object))?;
        if let Some(index) = obj.property_index(name) {
            let pid = PropertyId { object, index };
            if let Some(value) = self.read_property_raw(pid) {
                return Ok(value);
            }
            return Ok(obj.properties[index as usize].value.clone());
        }
        if let Some(value) = obj.dynamic_properties.get(name) {
            return Ok(value.clone());
        }
        if let Some(value) = self.dynamic_common_property(object, name) {
            return Ok(value);
        }
        Err(RuntimeError::UnknownProperty {
            object,
            property: name.to_string(),
        })
    }

    pub fn get_root_property(&self, name: &str) -> Result<QmlValue, RuntimeError> {
        let root = self
            .root
            .ok_or_else(|| RuntimeError::message("no QML document is loaded"))?;
        self.get_property(root, name)
    }

    /// Write a property from the host. Breaks any active binding on the
    /// property, coerces the value to the declared kind and queues change
    /// signals. Call [`Engine::flush`] to settle dependent bindings/handlers.
    pub fn set_property(
        &mut self,
        object: ObjectId,
        name: &str,
        value: impl Into<QmlValue>,
    ) -> Result<(), RuntimeError> {
        let value = value.into();
        let pid = self.property_id(object, name);
        match pid {
            Some(pid) => self
                .assign_property_id(pid, value, true, false)
                .map(|_| ())
                .map_err(RuntimeError::from),
            None => {
                let lenient = !self.config.strict;
                let (previous, accepted) = {
                    let obj = self
                        .objects
                        .get_mut(&object)
                        .ok_or(RuntimeError::UnknownObject(object))?;
                    if obj.dynamic_properties.contains_key(name) || lenient {
                        let previous = obj.dynamic_properties.get(name).cloned();
                        obj.dynamic_properties
                            .insert(name.to_string(), value.clone());
                        (previous, true)
                    } else {
                        (None, false)
                    }
                };
                if !accepted {
                    return Err(RuntimeError::UnknownProperty {
                        object,
                        property: name.to_string(),
                    });
                }
                // Dynamic writes take no `after_property_change` path, so
                // index + dirty here explicitly (host-set frame slots land
                // on this branch for lenient media objects).
                self.index_video_slot_write(object, name, &value);
                if previous.as_ref() != Some(&value) {
                    self.note_object_dirty(object);
                }
                Ok(())
            }
        }
    }

    pub fn set_root_property(
        &mut self,
        name: &str,
        value: impl Into<QmlValue>,
    ) -> Result<(), RuntimeError> {
        let root = self
            .root
            .ok_or_else(|| RuntimeError::message("no QML document is loaded"))?;
        self.set_property(root, name, value)
    }

    pub(crate) fn assign_named_property(
        &mut self,
        object: ObjectId,
        name: &str,
        value: QmlValue,
        break_binding: bool,
        from_js: bool,
    ) -> Result<bool, JsError> {
        let Some(pid) = self.property_id(object, name) else {
            if self.config.strict {
                return Err(JsError::new(format!(
                    "unknown property '{name}' on object {object}"
                )));
            }
            let Some(obj) = self.objects.get_mut(&object) else {
                return Err(JsError::new(format!("unknown object {object}")));
            };
            let previous = obj.dynamic_properties.get(name).cloned();
            obj.dynamic_properties
                .insert(name.to_string(), value.clone());
            self.index_video_slot_write(object, name, &value);
            if previous.as_ref() != Some(&value) {
                self.note_object_dirty(object);
            }
            return Ok(true);
        };
        self.assign_property_id(pid, value, break_binding, from_js)
    }

    pub(crate) fn assign_property_id(
        &mut self,
        pid: PropertyId,
        value: QmlValue,
        break_binding: bool,
        from_js: bool,
    ) -> Result<bool, JsError> {
        if self.aliases.contains_key(&pid) {
            if let Some(target) = self.ensure_alias_resolved(pid) {
                match target {
                    AliasTarget::Property(target_pid) => {
                        return self.assign_property_id(target_pid, value, break_binding, from_js);
                    }
                    AliasTarget::Object(_) => {
                        return Err(JsError::new("cannot assign to an object alias property"));
                    }
                    AliasTarget::Synthetic { .. } => {
                        return Err(JsError::new(
                            "cannot assign to a computed child-list property",
                        ));
                    }
                }
            }
        }
        let (kind, readonly, old_value, prop_name) = {
            let (_, property) = self
                .property_info(pid)
                .ok_or_else(|| JsError::new(format!("unknown property {pid}")))?;
            (
                property.kind,
                property.readonly,
                property.value.clone(),
                property.name.clone(),
            )
        };
        if from_js && readonly {
            return Err(JsError::new(format!(
                "cannot assign to read-only property '{prop_name}'"
            )));
        }
        if break_binding {
            self.remove_binding_for_property(pid);
        }
        let coerced = value.coerce(kind);
        if values_equal(&old_value, &coerced) {
            return Ok(false);
        }
        if !self.behavior_bypass
            && !self.suppress_behaviors
            && self.behaviors.contains_key(&pid)
            && self.start_behavior(pid, old_value.clone(), coerced.clone())
        {
            return Ok(true);
        }
        let updated = self
            .objects
            .get_mut(&pid.object)
            .and_then(|obj| obj.properties.get_mut(pid.index as usize))
            .map(|property| {
                property.value = coerced.clone();
            })
            .is_some();
        if !updated {
            return Err(JsError::new(format!("unknown property {pid}")));
        }
        self.after_property_change(pid, old_value, coerced);
        Ok(true)
    }

    pub(crate) fn after_property_change(
        &mut self,
        pid: PropertyId,
        old_value: QmlValue,
        new_value: QmlValue,
    ) {
        crate::profile::inc(&crate::profile::PROP_CHANGES);
        let dependents = self.reverse_deps.get(&pid).cloned().unwrap_or_default();
        for binding in dependents {
            self.enqueue_dirty(binding);
        }
        if let Some(aliases) = self.reverse_aliases.get(&pid).cloned() {
            for alias_pid in aliases {
                let alias_message = self
                    .property_info(alias_pid)
                    .map(|(obj, prop)| (obj.id, prop.name.clone()));
                if let Some(property) = self
                    .objects
                    .get_mut(&alias_pid.object)
                    .and_then(|obj| obj.properties.get_mut(alias_pid.index as usize))
                {
                    property.value = new_value.clone();
                }
                let alias_dependents = self
                    .reverse_deps
                    .get(&alias_pid)
                    .cloned()
                    .unwrap_or_default();
                for binding in alias_dependents {
                    self.enqueue_dirty(binding);
                }
                if let Some((alias_object, alias_name)) = alias_message {
                    self.pending_signals.push_back(PendingSignal {
                        object: alias_object,
                        signal: format!("{alias_name}Changed"),
                        args: Vec::new(),
                    });
                }
            }
        }
        let (object_id, prop_name, builtin, type_name) = match self.property_info(pid) {
            Some((obj, property)) => (
                obj.id,
                property.name.clone(),
                obj.builtin,
                obj.type_name.clone(),
            ),
            None => return,
        };
        self.index_video_slot_write(object_id, &prop_name, &new_value);
        self.note_object_dirty(object_id);
        if builtin == BuiltinKind::Connections {
            self.connection_index_dirty = true;
        }
        let changed_signal = PendingSignal {
            object: object_id,
            signal: format!("{prop_name}Changed"),
            args: Vec::new(),
        };
        if !self.geometry_active
            && (matches!(
                prop_name.as_str(),
                "x" | "y"
                    | "width"
                    | "height"
                    | "implicitWidth"
                    | "implicitHeight"
                    | "visible"
                    | "spacing"
                    | "padding"
                    | "columns"
                    | "rows"
                    | "flow"
                    | "text"
                    | "font"
                    | "pixelSize"
                    | "pointSize"
                    | "family"
                    | "bold"
                    | "italic"
                    | "weight"
                    | "letterSpacing"
                    | "wordSpacing"
                    | "lineHeight"
                    | "wrapMode"
                    | "elide"
                    | "maximumLineCount"
                    | "leftPadding"
                    | "rightPadding"
                    | "topPadding"
                    | "bottomPadding"
                    | "fillWidth"
                    | "fillHeight"
                    | "preferredWidth"
                    | "preferredHeight"
                    | "minimumWidth"
                    | "minimumHeight"
                    | "maximumWidth"
                    | "maximumHeight"
            ) || builtin == BuiltinKind::Anchors
                || builtin == BuiltinKind::Layout)
        {
            self.geometry_dirty = true;
        }
        if let Some(listeners) = self
            .native_property_listeners
            .get(&(object_id, prop_name.clone()))
            .cloned()
        {
            for listener in listeners {
                if let Ok(mut listener) = listener.try_borrow_mut() {
                    listener(self, object_id, &prop_name, &new_value);
                }
            }
        }
        // Focus, state and text input side effects.
        if !self.focus_updating && prop_name == "focus" {
            if new_value.is_truthy() {
                self.request_active_focus(object_id);
            } else {
                self.release_focus(object_id);
            }
        }
        if !self.focus_updating && prop_name == "activeFocus" && new_value.is_truthy() {
            self.request_active_focus(object_id);
        }
        if prop_name == "state" && type_name != "State" {
            if self.state_sync_needed {
                // Initial load/state bindings are still settling; the flush
                // state-sync pass will apply the final state once values and
                // transition declarations are ready.
            } else {
                let new_state = new_value.to_js_string();
                self.on_state_property_changed(object_id, &new_state);
            }
        }
        if type_name == "State" && matches!(prop_name.as_str(), "when" | "name") {
            self.state_sync_needed = true;
        }
        if type_name == "PropertyChanges" && prop_name != "objectName" {
            if let Some(state) = self.objects.get(&object_id).and_then(|obj| obj.parent) {
                if let Some(owner) = self.objects.get(&state).and_then(|obj| obj.parent) {
                    self.state_reapply_needed.insert(owner);
                    self.state_sync_needed = true;
                }
            }
        }
        if is_text_input_type(&type_name) && !self.text_input_internal.contains(&object_id) {
            self.on_text_input_property_changed(object_id, &prop_name);
        }
        if matches!(prop_name.as_str(), "activeFocus" | "focus") && is_text_input_type(&type_name) {
            self.refresh_text_input_display(object_id);
        }
        match builtin {
            BuiltinKind::Timer => match prop_name.as_str() {
                "running" => {
                    if new_value.is_truthy() {
                        self.timer_elapsed.insert(object_id, 0.0);
                        self.timer_on_start_fired.remove(&object_id);
                        let triggered_on_start = self
                            .get_property(object_id, "triggeredOnStart")
                            .map(|value| value.is_truthy())
                            .unwrap_or(false);
                        if triggered_on_start && !old_value.is_truthy() {
                            self.timer_on_start_fired.insert(object_id);
                            self.pending_signals.push_back(PendingSignal {
                                object: object_id,
                                signal: "triggered".to_string(),
                                args: Vec::new(),
                            });
                        }
                    } else {
                        self.timer_elapsed.remove(&object_id);
                        self.timer_on_start_fired.remove(&object_id);
                    }
                }
                "interval" => {
                    let running = self
                        .get_property(object_id, "running")
                        .map(|value| value.is_truthy())
                        .unwrap_or(false);
                    if running {
                        self.timer_elapsed.insert(object_id, 0.0);
                    }
                }
                "triggeredOnStart" => {
                    // Property bindings evaluate in declaration order; if
                    // `running` was evaluated before `triggeredOnStart`, honor
                    // triggeredOnStart once the timer was just started.
                    let running = self
                        .get_property(object_id, "running")
                        .map(|value| value.is_truthy())
                        .unwrap_or(false);
                    let just_started = self
                        .timer_elapsed
                        .get(&object_id)
                        .is_some_and(|elapsed| *elapsed == 0.0);
                    if new_value.is_truthy()
                        && !old_value.is_truthy()
                        && running
                        && just_started
                        && self.timer_on_start_fired.insert(object_id)
                    {
                        self.pending_signals.push_back(PendingSignal {
                            object: object_id,
                            signal: "triggered".to_string(),
                            args: Vec::new(),
                        });
                    }
                }
                _ => {}
            },
            BuiltinKind::Animation => {
                let is_frame = self
                    .objects
                    .get(&object_id)
                    .is_some_and(|obj| obj.type_name == "FrameAnimation");
                if is_frame {
                    if prop_name == "running" {
                        if new_value.is_truthy() {
                            self.frame_elapsed.insert(object_id, 0.0);
                            let previous = self.behavior_bypass;
                            self.behavior_bypass = true;
                            for name in ["frameTime", "smoothFrameTime", "elapsedTime"] {
                                let _ = self.assign_named_property(
                                    object_id,
                                    name,
                                    QmlValue::Number(0.0),
                                    false,
                                    false,
                                );
                            }
                            self.behavior_bypass = previous;
                        } else {
                            self.frame_elapsed.remove(&object_id);
                        }
                    }
                } else if prop_name == "running" {
                    if new_value.is_truthy() {
                        self.start_animation(object_id);
                    } else {
                        self.animations.remove(&object_id);
                    }
                } else if matches!(
                    prop_name.as_str(),
                    "property" | "target" | "from" | "to" | "duration" | "loops" | "direction"
                ) {
                    let parent_group = self
                        .objects
                        .get(&object_id)
                        .and_then(|obj| obj.parent)
                        .filter(|parent| {
                            self.objects
                                .get(parent)
                                .is_some_and(|obj| obj.builtin == BuiltinKind::AnimationGroup)
                        });
                    if let Some(parent) = parent_group {
                        if self.read_bool_property(parent, "running") {
                            self.enqueue_container(parent);
                        }
                    } else if self.read_bool_property(object_id, "running") {
                        // Bindings on the animation's parameters may evaluate in
                        // any order; restart once they settle.
                        self.start_animation(object_id);
                    }
                }
            }
            BuiltinKind::Binding => {
                if matches!(prop_name.as_str(), "target" | "property" | "value" | "when") {
                    self.apply_binding_element(object_id);
                }
            }
            BuiltinKind::Loader => {
                if matches!(
                    prop_name.as_str(),
                    "active" | "source" | "sourceComponent" | "asynchronous" | "activeAsync"
                ) {
                    self.enqueue_container(object_id);
                }
            }
            BuiltinKind::Repeater | BuiltinKind::Instantiator => {
                if matches!(prop_name.as_str(), "model" | "delegate") {
                    self.enqueue_container(object_id);
                }
            }
            BuiltinKind::ListView | BuiltinKind::GridView => {
                if prop_name == "currentIndex" {
                    self.sync_view_selection(object_id);
                }
                if matches!(
                    prop_name.as_str(),
                    "model" | "delegate" | "header" | "footer"
                ) {
                    self.enqueue_container(object_id);
                } else if matches!(
                    prop_name.as_str(),
                    "orientation"
                        | "spacing"
                        | "cacheBuffer"
                        | "width"
                        | "height"
                        | "contentX"
                        | "contentY"
                        | "cellWidth"
                        | "cellHeight"
                        | "flow"
                ) && !self.geometry_active
                    && !self.layout_active
                {
                    self.geometry_dirty = true;
                }
            }
            BuiltinKind::ListElement => {}
            BuiltinKind::ListModel => {}
            BuiltinKind::ObjectModel => {
                if prop_name == "values" {
                    self.sync_object_model_change(object_id, &old_value, &new_value);
                    self.notify_model_changed(object_id);
                }
            }
            BuiltinKind::ScriptModel => {
                if prop_name == "values"
                    || prop_name == "objectProp"
                    || prop_name == "comparisonMode"
                {
                    self.notify_model_changed(object_id);
                }
            }
            BuiltinKind::AnimationGroup => {
                if prop_name == "running" {
                    if new_value.is_truthy() {
                        self.enqueue_container(object_id);
                    } else {
                        self.animation_groups.remove(&object_id);
                    }
                } else if matches!(prop_name.as_str(), "loops" | "target" | "property")
                    && self.read_bool_property(object_id, "running")
                {
                    self.enqueue_container(object_id);
                }
            }
            BuiltinKind::Behavior => {}
            BuiltinKind::Anchors => {
                if let Some(owner) = self.group_owners.get(&object_id).copied() {
                    self.update_anchor_chain(owner, true);
                }
            }
            BuiltinKind::Layout => {
                if !self.layout_active {
                    self.geometry_dirty = true;
                }
            }
            _ => {}
        }
        if matches!(prop_name.as_str(), "x" | "y" | "width" | "height") {
            if !self.geometry_active && !self.layout_active {
                self.geometry_dirty = true;
            }
        }
        let inside_js = self.js.is_none() && self.js_reentry.is_some();
        if self.geometry_active
            || self.load_txn.is_some()
            || self.in_binding_eval
            || !inside_js
            || self.signal_depth >= 64
        {
            self.pending_signals.push_back(changed_signal);
        } else {
            self.signal_depth += 1;
            self.dispatch_event(PendingEvent::Signal(changed_signal));
            self.signal_depth -= 1;
        }
    }

    // -----------------------------------------------------------------------
    // Arena creation / destruction
    // -----------------------------------------------------------------------

    pub(crate) fn allocate_object_id(&mut self) -> ObjectId {
        let id = ObjectId(self.next_object_id);
        self.next_object_id += 1;
        id
    }

    pub(crate) fn allocate_scope_id(&mut self) -> ScopeId {
        let id = ScopeId(self.next_scope_id);
        self.next_scope_id += 1;
        id
    }

    pub(crate) fn insert_scope(&mut self, scope: ScopeData) -> ScopeId {
        let id = scope.id;
        self.scopes.insert(id, scope);
        if let Some(txn) = self.load_txn.as_mut() {
            txn.scopes.push(id);
        }
        id
    }

    pub(crate) fn insert_object(&mut self, object: QmlObject) -> ObjectId {
        let id = object.id;
        if object.builtin == BuiltinKind::Connections {
            self.connection_objects.push(id);
            self.connection_index_dirty = true;
        }
        let is_state_related = matches!(
            object.type_name.as_str(),
            "State" | "PropertyChanges" | "Transition" | "AnchorChanges"
        );
        let has_state_property = object.property_index("state").is_some();
        self.objects.insert(id, object);
        self.geometry_dirty = true;
        self.note_object_dirty(id);
        // Backfill the video-slot index for objects that carried the
        // marker before insertion (native media objects set it right
        // after creation, so this is normally a no-op miss path).
        if let Some(obj) = self.objects.get(&id) {
            if let Some(value) = obj
                .dynamic_properties
                .get("__kaniFrameSlot")
                .cloned()
                .or_else(|| obj.property("__kaniFrameSlot").map(|p| p.value.clone()))
            {
                self.index_video_slot_write(id, "__kaniFrameSlot", &value);
            }
        }
        if is_state_related || has_state_property {
            self.state_sync_needed = true;
        }
        if let Some(txn) = self.load_txn.as_mut() {
            txn.objects.push(id);
        }
        id
    }

    /// Destroy an object and its children, detaching bindings and events.
    pub fn destroy_object(&mut self, object: ObjectId) -> bool {
        if self.objects.get(&object).is_none() {
            return false;
        }
        // The parent subtree (and the whole document when the destroyed
        // object is a root-level orphan) changed.
        match self.objects.get(&object).and_then(|obj| obj.parent) {
            Some(parent) => self.note_object_dirty(parent),
            None => self.mark_frame_dirty(),
        }
        self.remove_video_slot_index(object);
        if self.connection_objects.contains(&object) {
            self.connection_objects.retain(|id| *id != object);
            self.connection_index_dirty = true;
        }
        let Some(obj) = self.objects.get(&object) else {
            return false;
        };
        if obj.destroyed {
            return false;
        }
        let builtin = obj.builtin;
        let parent = obj.parent;
        let children = obj.children.clone();
        let destruction_handlers = obj.handlers.get("destruction").cloned().unwrap_or_default();
        let mut affected_containers: Vec<ObjectId> = Vec::new();
        for (container, items) in self.container_instances.iter_mut() {
            if *container != object && items.contains(&object) {
                items.retain(|id| *id != object);
                affected_containers.push(*container);
            }
        }
        self.cancel_async_job(object);
        self.native_methods.retain(|(owner, _), _| *owner != object);
        self.native_property_listeners
            .retain(|(owner, _), _| *owner != object);
        let owned_groups: Vec<ObjectId> = self
            .group_objects
            .iter()
            .filter(|((owner, _), _)| *owner == object)
            .map(|(_, group)| *group)
            .collect();
        self.group_objects
            .retain(|(owner, _), group| *owner != object && *group != object);
        self.group_owners.remove(&object);
        self.aliases.retain(|pid, _| pid.object != object);
        self.alias_targets.retain(|pid, target| {
            pid.object != object
                && match target {
                    AliasTarget::Property(target_pid) => target_pid.object != object,
                    AliasTarget::Object(target_object) => *target_object != object,
                    AliasTarget::Synthetic {
                        object: target_object,
                        ..
                    } => *target_object != object,
                }
        });
        self.reverse_aliases.retain(|target, aliases| {
            target.object != object && {
                aliases.retain(|alias| alias.object != object);
                !aliases.is_empty()
            }
        });
        self.behaviors
            .retain(|pid, behavior| pid.object != object && *behavior != object);
        self.behaviors_running.retain(|pid, _| pid.object != object);
        self.animation_groups.remove(&object);
        for group in owned_groups {
            if self.objects.contains_key(&group) {
                self.destroy_object(group);
            }
        }
        if self.active_focus == Some(object)
            || self
                .active_focus
                .map(|focused| self.focus_ancestors(focused).contains(&object))
                .unwrap_or(false)
        {
            self.set_active_focus_internal(None);
        }
        self.owner_states.remove(&object);
        self.state_reapply_needed.remove(&object);
        self.active_state_transitions.retain(|transition| {
            transition.owner != object && transition.transition != Some(object)
        });
        self.text_input_internal.remove(&object);
        self.text_input_focus_was_active.remove(&object);
        self.timer_on_start_fired.remove(&object);
        if self.key_event_object == Some(object) {
            self.key_event_object = None;
        }
        if let Some(obj) = self.objects.get_mut(&object) {
            obj.destroyed = true;
        }
        self.signal_connection_index.clear();
        self.ident_resolution_cache.clear();
        self.ident_cache_scope = None;
        self.signal_connections.retain(|connection| {
            if connection.object == object || connection.scope == object {
                return false;
            }
            if let QmlValue::Function(FunctionRef::Qml { owner, .. }) = &connection.callback {
                return *owner != object;
            }
            true
        });
        for handler in destruction_handlers {
            self.execute_handler(&handler, &[]);
        }
        if builtin == BuiltinKind::Loader {
            if let Some(Some(item)) = self.loader_items.remove(&object) {
                if item != object && self.objects.contains_key(&item) {
                    self.destroy_object(item);
                }
            }
        } else if matches!(
            builtin,
            BuiltinKind::Repeater
                | BuiltinKind::Instantiator
                | BuiltinKind::ListView
                | BuiltinKind::GridView
        ) {
            if let Some(items) = self.container_instances.remove(&object) {
                for item in items {
                    if item != object && self.objects.contains_key(&item) {
                        self.destroy_object(item);
                    }
                }
            }
            if let Some(Some(header)) = self.view_header_instances.remove(&object) {
                if header != object && self.objects.contains_key(&header) {
                    self.destroy_object(header);
                }
            }
            if let Some(Some(footer)) = self.view_footer_instances.remove(&object) {
                if footer != object && self.objects.contains_key(&footer) {
                    self.destroy_object(footer);
                }
            }
            if let Some(sections) = self.view_section_instances.remove(&object) {
                for section in sections {
                    if section != object && self.objects.contains_key(&section) {
                        self.destroy_object(section);
                    }
                }
            }
        }
        self.model_rows.remove(&object);
        self.list_model_roles.remove(&object);
        self.container_component.remove(&object);
        self.container_roles.remove(&object);
        self.view_header_instances.remove(&object);
        self.view_footer_instances.remove(&object);
        self.view_section_instances.remove(&object);
        self.pending_destroy.retain(|id| *id != object);
        self.pending_container_set.remove(&object);
        self.pending_containers.retain(|item| *item != object);
        self.loader_items.remove(&object);
        for (_, item) in self.loader_items.iter_mut() {
            if *item == Some(object) {
                *item = None;
            }
        }
        for items in self.container_instances.values_mut() {
            items.retain(|id| *id != object);
        }
        // Remove from parent's children.
        if let Some(parent) = parent {
            if let Some(parent_obj) = self.objects.get_mut(&parent) {
                parent_obj.children.retain(|child| *child != object);
            }
        }
        // Remove ids pointing at this object.
        for scope in self.scopes.values_mut() {
            scope.ids.retain(|_, value| *value != object);
        }
        // Remove bindings targeting this object's properties.
        let pids: Vec<PropertyId> = self
            .objects
            .get(&object)
            .map(|obj| obj.properties.iter().map(|property| property.id).collect())
            .unwrap_or_default();
        for pid in pids {
            self.remove_binding_for_property(pid);
            self.reverse_deps.remove(&pid);
        }
        // Remove bindings owned/evaluated on this object (dependencies).
        let binding_ids: Vec<BindingId> = self.bindings.keys().copied().collect();
        for bid in binding_ids {
            let target_object = self.bindings.get(&bid).map(|binding| binding.target.object);
            if target_object == Some(object) {
                self.remove_binding(bid);
            }
        }
        self.timer_elapsed.remove(&object);
        self.timer_on_start_fired.remove(&object);
        self.text_input_internal.remove(&object);
        self.owner_states.remove(&object);
        if self.key_event_object == Some(object) {
            self.key_event_object = None;
        }
        self.script_sources.remove(&object);
        self.frame_elapsed.remove(&object);
        self.animations.remove(&object);
        let stale_animations: Vec<ObjectId> = self
            .animations
            .iter()
            .filter(|(id, node)| **id == object || timeline_targets_object(node, object))
            .map(|(id, _)| *id)
            .collect();
        for id in stale_animations {
            self.animations.remove(&id);
        }
        self.animation_groups.remove(&object);
        let stale_groups: Vec<ObjectId> = self
            .animation_groups
            .iter()
            .filter(|(id, node)| **id == object || timeline_targets_object(node, object))
            .map(|(id, _)| *id)
            .collect();
        for id in stale_groups {
            self.animation_groups.remove(&id);
        }
        self.singletons.retain(|_, id| *id != object);
        self.root = self.root.filter(|id| *id != object);
        self.pending_signals.retain(|event| event.object != object);
        self.pending_completions.retain(|id| *id != object);
        if let Some(obj) = self.objects.get_mut(&object) {
            obj.destroyed = true;
        }
        for child in children {
            self.destroy_object(child);
        }
        self.objects.remove(&object);
        // Drop scopes owned by this object (and any scope whose owner no
        // longer exists), plus any binding still pointing at a stale scope.
        let stale_scopes: Vec<ScopeId> = self
            .scopes
            .iter()
            .filter(|(_, scope)| {
                scope.scope_object == object || !self.objects.contains_key(&scope.scope_object)
            })
            .map(|(id, _)| *id)
            .collect();
        if !stale_scopes.is_empty() {
            for scope in &stale_scopes {
                self.scopes.remove(scope);
                self.scope_imports.remove(scope);
            }
            let stale_bindings: Vec<BindingId> = self
                .bindings
                .iter()
                .filter(|(_, binding)| {
                    binding
                        .lexical_scope
                        .is_some_and(|scope| stale_scopes.contains(&scope))
                })
                .map(|(id, _)| *id)
                .collect();
            for bid in stale_bindings {
                self.remove_binding(bid);
            }
        }
        if !affected_containers.is_empty() {
            self.sync_containers_after_instance_loss(affected_containers);
        }
        let scoped_hooks = self
            .native_object_destroy_hooks
            .remove(&object)
            .unwrap_or_default();
        let global_hooks = self.native_destroy_hooks.clone();
        for hook in scoped_hooks.into_iter().chain(global_hooks) {
            let mut hook = hook.borrow_mut();
            hook(self, object);
        }
        true
    }

    // -----------------------------------------------------------------------
    // Bindings
    // -----------------------------------------------------------------------

    /// Install a reactive binding on `object.name`, replacing any previous
    /// binding. The expression is evaluated on the next [`Engine::flush`].
    pub fn add_binding(
        &mut self,
        object: ObjectId,
        property: &str,
        source: impl Into<String>,
    ) -> Result<(), RuntimeError> {
        let pid =
            self.property_id(object, property)
                .ok_or_else(|| RuntimeError::UnknownProperty {
                    object,
                    property: property.to_string(),
                })?;
        self.install_binding(pid, source.into(), None);
        Ok(())
    }

    pub(crate) fn install_binding(
        &mut self,
        target: PropertyId,
        source: String,
        line: Option<usize>,
    ) -> BindingId {
        self.install_binding_with_scope(target, source, line, None)
    }

    pub(crate) fn install_binding_with_scope(
        &mut self,
        target: PropertyId,
        source: String,
        line: Option<usize>,
        lexical_scope: Option<ScopeId>,
    ) -> BindingId {
        if let Some(old) = self.target_bindings.remove(&target) {
            self.remove_binding(old);
        }
        let id = BindingId(self.next_binding_id);
        self.next_binding_id += 1;
        let binding = Binding {
            id,
            target,
            source,
            line,
            lexical_scope,
            deps: Vec::new(),
            state: BindingState::Dirty,
            error: None,
            error_diagnostic: None,
            disabled: false,
        };
        self.bindings.insert(id, binding);
        self.target_bindings.insert(target, id);
        if let Some(txn) = self.load_txn.as_mut() {
            txn.bindings.push(id);
        }
        self.enqueue_dirty(id);
        id
    }

    pub(crate) fn remove_binding(&mut self, bid: BindingId) {
        let Some(binding) = self.bindings.remove(&bid) else {
            return;
        };
        for dep in &binding.deps {
            if let Some(list) = self.reverse_deps.get_mut(dep) {
                list.retain(|item| *item != bid);
                if list.is_empty() {
                    self.reverse_deps.remove(dep);
                }
            }
        }
        if self.target_bindings.get(&binding.target) == Some(&bid) {
            self.target_bindings.remove(&binding.target);
        }
        self.dirty_set.remove(&bid);
        self.dirty.retain(|id| *id != bid);
    }

    pub(crate) fn remove_binding_for_property(&mut self, target: PropertyId) {
        if let Some(bid) = self.target_bindings.remove(&target) {
            self.remove_binding(bid);
        }
    }

    fn enqueue_dirty(&mut self, bid: BindingId) {
        let eligible = self
            .bindings
            .get(&bid)
            .is_some_and(|binding| !binding.disabled);
        if !eligible {
            return;
        }
        if self.dirty_set.insert(bid) {
            self.dirty.push_back(bid);
        }
        if let Some(binding) = self.bindings.get_mut(&bid) {
            if binding.state != BindingState::Evaluating {
                binding.state = BindingState::Dirty;
            }
        }
    }

    /// Evaluate all dirty bindings and dispatch queued signal/completion
    /// handlers until the engine reaches a fixed point.
    pub fn flush(&mut self) {
        let _flush_guard = crate::profile::Guard::start(&crate::profile::FLUSH_TOTAL_NS);
        crate::profile::inc(&crate::profile::FLUSH_CALLS);
        let max_steps = self.config.max_flush_steps.max(1);
        let mut steps = 0usize;
        let mut async_remaining = self.async_budget;
        let mut deferred_drained = false;
        loop {
            if let Some(bid) = self.dirty.pop_front() {
                self.dirty_set.remove(&bid);
                steps += 1;
                if steps > max_steps {
                    self.diagnostics.push(Diagnostic::new(
                        Severity::Error,
                        "flush step limit exceeded (possible reactive loop)",
                    ));
                    self.dirty.clear();
                    self.dirty_set.clear();
                    self.pending_signals.clear();
                    self.pending_completions.clear();
                    break;
                }
                self.evaluate_binding(bid);
                continue;
            }
            if let Some(object) = self.pending_destroy.pop_front() {
                steps += 1;
                if steps > max_steps {
                    self.diagnostics.push(Diagnostic::new(
                        Severity::Error,
                        "flush step limit exceeded (possible event loop)",
                    ));
                    self.pending_signals.clear();
                    self.pending_completions.clear();
                    self.pending_containers.clear();
                    self.pending_container_set.clear();
                    self.pending_destroy.clear();
                    break;
                }
                if self.objects.contains_key(&object) {
                    let _g = crate::profile::Guard::start(&crate::profile::DESTROY_NS);
                    crate::profile::inc(&crate::profile::DESTROY_CALLS);
                    self.destroy_object(object);
                }
                continue;
            }
            if let Some(container) = self.pending_containers.pop_front() {
                self.pending_container_set.remove(&container);
                steps += 1;
                if steps > max_steps {
                    self.diagnostics.push(Diagnostic::new(
                        Severity::Error,
                        "flush step limit exceeded (possible event loop)",
                    ));
                    self.pending_signals.clear();
                    self.pending_completions.clear();
                    self.pending_containers.clear();
                    self.pending_container_set.clear();
                    break;
                }
                let _g = crate::profile::Guard::start(&crate::profile::CONTAINER_NS);
                crate::profile::inc(&crate::profile::CONTAINER_CALLS);
                self.update_container(container);
                continue;
            }
            if async_remaining > 0 && !self.async_jobs.is_empty() {
                if self.advance_async_scheduler() {
                    async_remaining -= 1;
                    steps += 1;
                    if steps > max_steps {
                        self.diagnostics.push(Diagnostic::new(
                            Severity::Error,
                            "flush step limit exceeded (possible event loop)",
                        ));
                        self.pending_signals.clear();
                        self.pending_completions.clear();
                        break;
                    }
                    continue;
                }
            }
            let event = if let Some(signal) = self.pending_signals.pop_front() {
                Some(PendingEvent::Signal(signal))
            } else if let Some(object) = self.pending_completions.pop_front() {
                Some(PendingEvent::Completed(object))
            } else {
                None
            };
            let Some(event) = event else {
                if !deferred_drained {
                    deferred_drained = true;
                    if self.js.is_some() {
                        steps += 1;
                        if steps > max_steps {
                            self.diagnostics.push(Diagnostic::new(
                                Severity::Error,
                                "flush step limit exceeded (possible deferred callback loop)",
                            ));
                            break;
                        }
                        let mut js = self.js.take().expect("checked js engine");
                        let _g = crate::profile::Guard::start(&crate::profile::DEFERRED_NS);
                        let result = js.drain_deferred(self);
                        drop(_g);
                        self.js = Some(js);
                        if let Err(error) = result {
                            self.diagnostics.push(Diagnostic::new(
                                Severity::Error,
                                format!("deferred callback failed: {error}"),
                            ));
                        }
                        continue;
                    }
                }
                if self.state_sync_needed {
                    self.state_sync_needed = false;
                    steps += 1;
                    if steps > max_steps {
                        self.diagnostics.push(Diagnostic::new(
                            Severity::Error,
                            "flush step limit exceeded (possible state loop)",
                        ));
                        self.pending_signals.clear();
                        self.pending_completions.clear();
                        break;
                    }
                    let _g = crate::profile::Guard::start(&crate::profile::STATE_SYNC_NS);
                    crate::profile::inc(&crate::profile::STATE_SYNC_CALLS);
                    self.sync_states();
                    continue;
                }
                if self.geometry_dirty {
                    self.geometry_dirty = false;
                    steps += 1;
                    if steps > max_steps {
                        self.diagnostics.push(Diagnostic::new(
                            Severity::Error,
                            "flush step limit exceeded (possible geometry loop)",
                        ));
                        self.pending_signals.clear();
                        self.pending_completions.clear();
                        break;
                    }
                    let _g = crate::profile::Guard::start(&crate::profile::GEOMETRY_NS);
                    crate::profile::inc(&crate::profile::GEOMETRY_CALLS);
                    let _changed = self.resolve_geometry();
                    drop(_g);
                    if _changed {
                        continue;
                    }
                }
                break;
            };
            steps += 1;
            if steps > max_steps {
                self.diagnostics.push(Diagnostic::new(
                    Severity::Error,
                    "flush step limit exceeded (possible event loop)",
                ));
                self.pending_signals.clear();
                self.pending_completions.clear();
                break;
            }
            let _g = crate::profile::Guard::start(&crate::profile::DISPATCH_NS);
            crate::profile::inc(&crate::profile::DISPATCH_CALLS);
            crate::profile::inc(&crate::profile::SIGNALS_DISPATCHED);
            self.dispatch_event(event);
            drop(_g);
        }
        if self.flush_hooks_enabled {
            let hooks = self.native_flush_hooks.clone();
            for hook in hooks {
                let mut hook = hook.borrow_mut();
                hook(self);
            }
        }
        crate::profile::report_point("flush_end");
    }

    fn evaluate_binding(&mut self, bid: BindingId) {
        let Some(binding) = self.bindings.get(&bid).cloned() else {
            return;
        };
        self.load_stats.binding_evaluations += 1;
        crate::profile::inc(&crate::profile::BINDING_EVAL_CALLS);
        if binding.disabled {
            return;
        }
        if let Some(b) = self.bindings.get_mut(&bid) {
            b.state = BindingState::Evaluating;
        }
        let target = binding.target;
        let source_object = target.object;
        // Old dependencies are detached before re-registering fresh ones.
        let old_deps = binding.deps.clone();

        self.scope_stack.push(source_object);
        let previous_scope_override = self.binding_scope_override;
        self.binding_scope_override = binding.lexical_scope.map(|scope| (target.object, scope));
        self.dep_recorder = Some(std::mem::take(&mut self.dep_recorder_scratch));
        let mut js = match self.js.take() {
            Some(js) => js,
            None => {
                self.scope_stack.pop();
                self.binding_scope_override = previous_scope_override;
                if let Some(buffer) = self.dep_recorder.take() {
                    self.dep_recorder_scratch = buffer;
                }
                self.diagnostics.push(Diagnostic::new(
                    Severity::Error,
                    "internal error: js evaluator missing",
                ));
                return;
            }
        };
        self.js_reentry = js.fork();
        self.in_binding_eval = true;
        let _js_guard = crate::profile::Guard::start(&crate::profile::BINDING_EVAL_JS_NS);
        let result = js.eval(&binding.source, self);
        drop(_js_guard);
        self.in_binding_eval = false;
        self.js_reentry = None;
        self.js = Some(js);
        self.scope_stack.pop();
        self.binding_scope_override = previous_scope_override;
        let recorded = self.dep_recorder.take().unwrap_or_default();

        // Detach old reverse dependencies regardless of the result.
        for dep in &old_deps {
            if let Some(list) = self.reverse_deps.get_mut(dep) {
                list.retain(|item| *item != bid);
                if list.is_empty() {
                    self.reverse_deps.remove(dep);
                }
            }
        }

        let value = match result {
            Ok(value) => value,
            Err(error) => {
                let message = format!("binding for {target} failed: {error}");
                let mut recorded = recorded;
                let deps = if recorded.len() <= 8 {
                    let mut unique: Vec<PropertyId> = Vec::with_capacity(recorded.len());
                    for dep in recorded.drain(..) {
                        if !unique.contains(&dep) {
                            unique.push(dep);
                        }
                    }
                    unique
                } else {
                    let mut seen = HashSet::with_capacity(recorded.len());
                    let mut unique: Vec<PropertyId> = Vec::with_capacity(recorded.len());
                    for dep in recorded.drain(..) {
                        if seen.insert(dep) {
                            unique.push(dep);
                        }
                    }
                    unique
                };
                self.dep_recorder_scratch = recorded;
                for dep in &deps {
                    let entry = self.reverse_deps.entry(*dep).or_default();
                    if !entry.contains(&bid) {
                        entry.push(bid);
                    }
                }
                // Keep the binding retryable when its dependencies change;
                // transient undefined values during initial layout should not
                // permanently disable the binding. Genuine cycle errors below
                // are disabled explicitly.
                let previous_diagnostic = self
                    .bindings
                    .get(&bid)
                    .and_then(|b| b.error_diagnostic.clone());
                if let Some(previous) = previous_diagnostic {
                    if let Some(index) = self
                        .diagnostics
                        .iter()
                        .rposition(|diagnostic| diagnostic.message == previous)
                    {
                        self.diagnostics.remove(index);
                    }
                }
                let (object, property, line) = self
                    .property_info(target)
                    .map(|(obj, prop)| (obj.id, prop.name.clone(), binding.line))
                    .unwrap_or((source_object, target.to_string(), binding.line));
                let diagnostic = Diagnostic::new(
                    Severity::Error,
                    format!("{message} (property '{property}')"),
                )
                .with_object(object);
                let diagnostic = if let Some(line) = line {
                    diagnostic.with_line(line)
                } else {
                    diagnostic
                };
                let diagnostic_message = diagnostic.message.clone();
                if let Some(b) = self.bindings.get_mut(&bid) {
                    b.error = Some(message.clone());
                    b.state = BindingState::Error;
                    b.disabled = false;
                    b.deps = deps;
                    b.error_diagnostic = Some(diagnostic_message);
                }
                self.diagnostics.push(diagnostic);
                return;
            }
        };

        // Deduplicate dependencies while preserving first-read order.
        // Small lists (the common case: 0-2 deps) use a linear scan instead
        // of allocating a HashSet; larger lists keep the hashed path.
        let mut recorded = recorded;
        let deps = if recorded.len() <= 8 {
            let mut unique: Vec<PropertyId> = Vec::with_capacity(recorded.len());
            for dep in recorded.drain(..) {
                if !unique.contains(&dep) {
                    unique.push(dep);
                }
            }
            unique
        } else {
            let mut seen = HashSet::with_capacity(recorded.len());
            let mut unique: Vec<PropertyId> = Vec::with_capacity(recorded.len());
            for dep in recorded.drain(..) {
                if seen.insert(dep) {
                    unique.push(dep);
                }
            }
            unique
        };
        self.dep_recorder_scratch = recorded;
        // Move the deduplicated list straight into the binding (no clone).
        let deps_for_reverse = deps.clone();

        if let Some(b) = self.bindings.get_mut(&bid) {
            b.deps = deps;
        }

        let _cycle_guard = crate::profile::Guard::start(&crate::profile::BINDING_CYCLE_NS);
        let _has_cycle = self.binding_has_cycle(bid);
        drop(_cycle_guard);
        if _has_cycle {
            let target_name = self
                .property_info(target)
                .map(|(_, prop)| prop.name.clone())
                .unwrap_or_else(|| target.to_string());
            let message = format!(
                "binding cycle detected for property '{target_name}' on object {source_object}"
            );
            if let Some(b) = self.bindings.get_mut(&bid) {
                b.error = Some(message.clone());
                b.state = BindingState::Error;
                b.disabled = true;
                b.deps.clear();
            }
            self.diagnostics
                .push(Diagnostic::new(Severity::Error, message).with_object(source_object));
            return;
        }

        // Register fresh reverse dependencies.
        for dep in &deps_for_reverse {
            let entry = self.reverse_deps.entry(*dep).or_default();
            if !entry.contains(&bid) {
                entry.push(bid);
            }
        }

        let coerced = match self.property_info(target) {
            Some((_, property)) => value.coerce(property.kind),
            None => value,
        };
        let old_value = match self.property_info(target) {
            Some((_, property)) => property.value.clone(),
            None => QmlValue::Undefined,
        };
        let previous_diagnostic = self
            .bindings
            .get(&bid)
            .and_then(|b| b.error_diagnostic.clone());
        if let Some(previous) = previous_diagnostic {
            if let Some(index) = self
                .diagnostics
                .iter()
                .rposition(|diagnostic| diagnostic.message == previous)
            {
                self.diagnostics.remove(index);
            }
        }
        if let Some(b) = self.bindings.get_mut(&bid) {
            b.state = BindingState::Clean;
            b.error = None;
            b.error_diagnostic = None;
        }
        if !values_equal(&old_value, &coerced) {
            let updated = self
                .objects
                .get_mut(&target.object)
                .and_then(|obj| obj.properties.get_mut(target.index as usize))
                .map(|property| {
                    property.value = coerced.clone();
                })
                .is_some();
            if !updated {
                return;
            }
            self.after_property_change(target, old_value, coerced);
        }
    }

    fn binding_has_cycle(&self, start: BindingId) -> bool {
        let mut stack = vec![start];
        // Linear-scan visited list: the walk is tiny in practice (median
        // ~13 bindings), so avoiding a HashSet allocation per evaluation
        // is a clear win; semantics (reachability back to ``start``) are
        // identical.
        let mut visited: Vec<BindingId> = Vec::new();
        while let Some(current) = stack.pop() {
            if visited.contains(&current) {
                continue;
            }
            visited.push(current);
            crate::profile::inc(&crate::profile::BINDING_CYCLE_VISITED);
            let Some(binding) = self.bindings.get(&current) else {
                continue;
            };
            for dep in &binding.deps {
                if *dep == binding.target {
                    return true;
                }
                if let Some(next) = self.target_bindings.get(dep) {
                    if *next == start {
                        return true;
                    }
                    if visited.contains(next) {
                        continue;
                    }
                    stack.push(*next);
                }
            }
        }
        false
    }

    pub fn binding_info(&self, object: ObjectId, property: &str) -> Option<BindingInfo> {
        let pid = self.property_id(object, property)?;
        let bid = *self.target_bindings.get(&pid)?;
        let binding = self.bindings.get(&bid)?;
        Some(self.snapshot_binding(binding))
    }

    fn snapshot_binding(&self, binding: &Binding) -> BindingInfo {
        let target_property = self
            .property_info(binding.target)
            .map(|(_, property)| property.name.clone())
            .unwrap_or_else(|| binding.target.to_string());
        let dependencies = binding
            .deps
            .iter()
            .map(|dep| {
                let name = self
                    .property_info(*dep)
                    .map(|(_, property)| property.name.clone())
                    .unwrap_or_else(|| dep.to_string());
                (dep.object, name)
            })
            .collect();
        BindingInfo {
            id: binding.id,
            target_object: binding.target.object,
            target_property,
            source: binding.source.clone(),
            line: binding.line,
            dependencies,
            dirty: binding.state == BindingState::Dirty,
            error: binding.error.clone(),
            disabled: binding.disabled,
        }
    }

    pub fn binding_error(&self, object: ObjectId, property: &str) -> Option<String> {
        let pid = self.property_id(object, property)?;
        let bid = *self.target_bindings.get(&pid)?;
        self.bindings.get(&bid).and_then(|b| b.error.clone())
    }

    pub fn dependencies_of(&self, object: ObjectId, property: &str) -> Vec<(ObjectId, String)> {
        self.binding_info(object, property)
            .map(|info| info.dependencies)
            .unwrap_or_default()
    }

    pub fn bindings(&self) -> Vec<BindingInfo> {
        let mut ids: Vec<BindingId> = self.bindings.keys().copied().collect();
        ids.sort();
        ids.into_iter()
            .filter_map(|id| self.bindings.get(&id).map(|b| self.snapshot_binding(b)))
            .collect()
    }

    // -----------------------------------------------------------------------
    // Signals, handlers and Connections
    // -----------------------------------------------------------------------

    /// Queue a signal emission. Handlers (inline and matching `Connections`)
    /// run on the next [`Engine::flush`].
    pub fn emit_signal(
        &mut self,
        object: ObjectId,
        signal: &str,
        args: Vec<QmlValue>,
    ) -> Result<(), RuntimeError> {
        if !self.objects.contains_key(&object) {
            return Err(RuntimeError::UnknownObject(object));
        }
        self.note_object_dirty(object);
        self.pending_signals.push_back(PendingSignal {
            object,
            signal: signal.to_string(),
            args,
        });
        Ok(())
    }

    /// Deliver a signal to already-connected handlers immediately when the
    /// engine is not inside a re-entrant geometry/binding pass; otherwise
    /// queue it for the next flush. Used for high-volume stream parsers so a
    /// large process output does not accumulate tens of thousands of queued
    /// signals.
    pub fn emit_signal_now(
        &mut self,
        object: ObjectId,
        signal: &str,
        args: Vec<QmlValue>,
    ) -> Result<(), RuntimeError> {
        if !self.objects.contains_key(&object) {
            return Err(RuntimeError::UnknownObject(object));
        }
        if !self.geometry_active
            && self.signal_depth < 64
            && (self.js.is_some() || self.js_reentry.is_some())
        {
            self.note_object_dirty(object);
            self.signal_depth += 1;
            self.dispatch_event(PendingEvent::Signal(PendingSignal {
                object,
                signal: signal.to_string(),
                args,
            }));
            self.signal_depth -= 1;
            Ok(())
        } else {
            self.emit_signal(object, signal, args)
        }
    }

    fn dispatch_event(&mut self, event: PendingEvent) {
        match event {
            PendingEvent::Signal(signal) => {
                let hooks = self.native_signal_hooks.clone();
                for hook in hooks {
                    let mut hook = hook.borrow_mut();
                    hook(self, signal.object, &signal.signal, &signal.args);
                }
                let mut handlers: Vec<Handler> = Vec::new();
                if let Some(object) = self.objects.get(&signal.object) {
                    if let Some(list) = object.handlers.get(&signal.signal) {
                        handlers.extend(list.iter().cloned());
                    }
                }
                if self.connection_index_dirty {
                    self.connection_index.clear();
                    for id in self.connection_objects.clone() {
                        let Some(connection) = self.objects.get(&id) else {
                            continue;
                        };
                        if connection.destroyed {
                            continue;
                        }
                        if let Some(target) = connection
                            .property("target")
                            .and_then(|property| property.value.as_object())
                        {
                            self.connection_index.entry(target).or_default().push(id);
                        }
                    }
                    self.connection_index_dirty = false;
                }
                let connection_ids = self
                    .connection_index
                    .get(&signal.object)
                    .cloned()
                    .unwrap_or_default();
                for connection_id in connection_ids {
                    let Some(connection) = self.objects.get(&connection_id) else {
                        continue;
                    };
                    let enabled = connection
                        .property("enabled")
                        .map(|property| property.value.is_truthy())
                        .unwrap_or(true);
                    if enabled {
                        if let Some(list) = connection.handlers.get(&signal.signal) {
                            handlers.extend(list.iter().cloned());
                        }
                    }
                }
                for handler in handlers {
                    self.execute_handler(&handler, &signal.args);
                }
                if self.signal_connection_index.is_empty() && !self.signal_connections.is_empty() {
                    for (index, connection) in self.signal_connections.iter().enumerate() {
                        self.signal_connection_index
                            .entry((connection.object, connection.signal.clone()))
                            .or_default()
                            .push(index);
                    }
                }
                let callbacks: Vec<SignalConnection> = self
                    .signal_connection_index
                    .get(&(signal.object, signal.signal.clone()))
                    .map(|indices| {
                        indices
                            .iter()
                            .filter_map(|&index| self.signal_connections.get(index))
                            .filter(|connection| self.objects.contains_key(&connection.object))
                            .cloned()
                            .collect()
                    })
                    .unwrap_or_default();
                for connection in callbacks {
                    self.invoke_signal_callback(connection, &signal.args);
                }
            }
            PendingEvent::Completed(object) => {
                let handlers = self
                    .objects
                    .get(&object)
                    .and_then(|obj| obj.handlers.get("completed"))
                    .cloned()
                    .unwrap_or_default();
                for handler in handlers {
                    self.execute_handler(&handler, &[]);
                }
            }
        }
    }

    fn execute_handler(&mut self, handler: &Handler, args: &[QmlValue]) {
        let _g = crate::profile::Guard::start(&crate::profile::HANDLER_NS);
        crate::profile::inc(&crate::profile::HANDLER_CALLS);
        let nested = self.js.is_none();
        let mut js = if let Some(js) = self.js.take() {
            js
        } else if let Some(js) = self.js_reentry.take() {
            js
        } else {
            return;
        };
        let previous_reentry = if nested { None } else { self.js_reentry.take() };
        self.js_reentry = js.fork();
        self.scope_stack.push(handler.owner);
        let result = js.exec(&handler.body, self, handler.params.as_ref(), args);
        self.scope_stack.pop();
        if nested {
            self.js_reentry = Some(js);
        } else {
            self.js_reentry = previous_reentry;
            self.js = Some(js);
        }
        match result {
            Ok(JsFlow::Normal(_)) | Ok(JsFlow::Return(_)) => {}
            Ok(JsFlow::Break) | Ok(JsFlow::Continue) => {
                self.diagnostics.push(
                    Diagnostic::new(Severity::Error, "loop control outside a loop in handler")
                        .with_object(handler.owner)
                        .with_line(handler.line),
                );
            }
            Err(error) => {
                self.diagnostics.push(
                    Diagnostic::new(
                        Severity::Error,
                        format!("handler '{}' failed: {error}", handler.signal),
                    )
                    .with_object(handler.owner)
                    .with_line(handler.line),
                );
            }
        }
    }

    fn invoke_signal_callback(&mut self, connection: SignalConnection, args: &[QmlValue]) {
        let nested = self.js.is_none();
        let mut js = if let Some(js) = self.js.take() {
            js
        } else if let Some(js) = self.js_reentry.take() {
            js
        } else {
            return;
        };
        let previous_reentry = if nested { None } else { self.js_reentry.take() };
        self.js_reentry = js.fork();
        let pushed = self.objects.contains_key(&connection.scope);
        if pushed {
            self.scope_stack.push(connection.scope);
        }
        let result = js.invoke_callable(self, connection.callback.clone(), args.to_vec());
        if pushed {
            self.scope_stack.pop();
        }
        if nested {
            self.js_reentry = Some(js);
        } else {
            self.js_reentry = previous_reentry;
            self.js = Some(js);
        }
        if let Err(error) = result {
            self.diagnostics.push(
                Diagnostic::new(
                    Severity::Error,
                    format!("signal '{}' callback failed: {error}", connection.signal),
                )
                .with_object(connection.object),
            );
        }
    }

    // -----------------------------------------------------------------------
    // Function invocation
    // -----------------------------------------------------------------------

    /// Call a QML-declared function from Rust.
    pub fn invoke(
        &mut self,
        object: ObjectId,
        function: &str,
        args: Vec<QmlValue>,
    ) -> Result<QmlValue, RuntimeError> {
        let Some(info) = self.function_info(object, function) else {
            if self.has_method(object, function) {
                return match self.call_method(object, function, &args) {
                    Some(Ok(value)) => Ok(value),
                    Some(Err(error)) => Err(RuntimeError::message(error.to_string())),
                    None => Err(RuntimeError::message(format!(
                        "unknown function '{function}'"
                    ))),
                };
            }
            return Err(RuntimeError::message(format!(
                "unknown function '{function}'"
            )));
        };
        let mut js = self
            .js
            .take()
            .ok_or_else(|| RuntimeError::message("js evaluator missing"))?;
        self.js_reentry = js.fork();
        self.scope_stack.push(object);
        let result = js.exec(&info.body, self, &info.params, &args);
        self.scope_stack.pop();
        self.js_reentry = None;
        self.js = Some(js);
        let value = result.map_err(RuntimeError::from)?.into_value()?;
        Ok(value)
    }

    /// Invoke a callable value (for example a callback stored by a native
    /// object such as `Canvas.requestAnimationFrame`) on behalf of the host.
    pub fn invoke_callable(
        &mut self,
        callback: QmlValue,
        args: Vec<QmlValue>,
    ) -> Result<QmlValue, RuntimeError> {
        let mut js = self
            .js
            .take()
            .ok_or_else(|| RuntimeError::message("js evaluator missing"))?;
        self.js_reentry = js.fork();
        let result = js.invoke_callable(self, callback, args);
        self.js_reentry = None;
        self.js = Some(js);
        result.map_err(RuntimeError::from)
    }

    /// Invoke a callable value with `object` as the active QML scope so that
    /// unqualified property names in the callback resolve on that object.
    pub fn invoke_callable_in_scope(
        &mut self,
        object: ObjectId,
        callback: QmlValue,
        args: Vec<QmlValue>,
    ) -> Result<QmlValue, RuntimeError> {
        let mut js = self
            .js
            .take()
            .ok_or_else(|| RuntimeError::message("js evaluator missing"))?;
        self.js_reentry = js.fork();
        self.scope_stack.push(object);
        let result = js.invoke_callable(self, callback, args);
        self.scope_stack.pop();
        self.js_reentry = None;
        self.js = Some(js);
        result.map_err(RuntimeError::from)
    }

    pub(crate) fn eval_constant(
        &mut self,
        scope_object: ObjectId,
        source: &str,
    ) -> Result<QmlValue, LoadError> {
        let mut js = self.js.take().ok_or_else(|| LoadError::Unsupported {
            what: "script evaluator unavailable".to_string(),
            line: 0,
        })?;
        self.js_reentry = js.fork();
        self.scope_stack.push(scope_object);
        let result = js.eval(source, self);
        self.scope_stack.pop();
        self.js_reentry = None;
        self.js = Some(js);
        result.map_err(|error| LoadError::Unsupported {
            what: format!("failed to evaluate constant array element: {error}"),
            line: 0,
        })
    }

    // -----------------------------------------------------------------------
    // Timers, animations and time
    // -----------------------------------------------------------------------

    /// Advance the headless clock by `dt_ms` milliseconds, fire due timers,
    /// advance basic animations and flush bindings/handlers.
    pub fn tick(&mut self, dt_ms: f64) {
        let dt = if dt_ms.is_finite() && dt_ms > 0.0 {
            dt_ms
        } else {
            0.0
        };
        self.clock_ms += dt;
        self.tick_flick(dt);

        let timer_ids: Vec<ObjectId> = self
            .objects
            .values()
            .filter(|obj| obj.builtin == BuiltinKind::Timer && !obj.destroyed)
            .map(|obj| obj.id)
            .collect();
        for object in &timer_ids {
            let running = self.read_bool_property(*object, "running");
            let paused = self.read_bool_property(*object, "paused");
            if running && !paused {
                *self.timer_elapsed.entry(*object).or_insert(0.0) += dt;
            }
        }

        self.advance_state_transitions(dt);
        self.advance_animations(dt);
        self.advance_animation_groups(dt);
        self.advance_behaviors(dt);
        self.advance_frame_animations(dt);

        let mut guard = 0usize;
        loop {
            guard += 1;
            if guard > 10_000 {
                self.diagnostics.push(Diagnostic::new(
                    Severity::Error,
                    "tick timer iteration limit exceeded",
                ));
                break;
            }
            let mut due = None;
            for object in &timer_ids {
                if !self.objects.contains_key(object) {
                    continue;
                }
                if !self.read_bool_property(*object, "running")
                    || self.read_bool_property(*object, "paused")
                {
                    continue;
                }
                let interval = self
                    .get_property(*object, "interval")
                    .ok()
                    .and_then(|value| value.as_f64())
                    .unwrap_or(1000.0)
                    .max(1.0);
                let elapsed = *self.timer_elapsed.get(object).unwrap_or(&0.0);
                if elapsed >= interval {
                    due = Some((*object, interval));
                    break;
                }
            }
            let Some((object, interval)) = due else {
                break;
            };
            let repeat = self.read_bool_property(object, "repeat");
            if let Some(elapsed) = self.timer_elapsed.get_mut(&object) {
                *elapsed -= interval;
                if *elapsed < 0.0 {
                    *elapsed = 0.0;
                }
            }
            if !repeat {
                let _ = self.assign_named_property(
                    object,
                    "running",
                    QmlValue::Bool(false),
                    false,
                    false,
                );
                self.timer_elapsed.remove(&object);
            }
            self.note_object_dirty(object);
            self.pending_signals.push_back(PendingSignal {
                object,
                signal: "triggered".to_string(),
                args: Vec::new(),
            });
            self.flush();
        }
        self.flush();
    }

    pub(crate) fn read_bool_property(&self, object: ObjectId, name: &str) -> bool {
        self.get_property(object, name)
            .map(|value| value.is_truthy())
            .unwrap_or(false)
    }

    fn apply_binding_element(&mut self, binding_object: ObjectId) {
        let Some(object) = self.objects.get(&binding_object) else {
            return;
        };
        let target = object.property("target").map(|p| p.value.clone());
        let property_name = object
            .property("property")
            .map(|p| p.value.to_js_string())
            .unwrap_or_default();
        let value = object
            .property("value")
            .map(|p| p.value.clone())
            .unwrap_or(QmlValue::Undefined);
        let when = object
            .property("when")
            .map(|p| p.value.is_truthy())
            .unwrap_or(true);
        if !when || property_name.is_empty() {
            return;
        }
        let Some(QmlValue::Object(target)) = target else {
            return;
        };
        let Some(pid) = self.property_id(target, &property_name) else {
            return;
        };
        // A Binding element takes ownership of the target property while it
        // is active, replacing a previous binding.
        let _ = self.assign_property_id(pid, value, true, false);
    }

    fn animation_loops(&self, animation: ObjectId) -> i64 {
        self.objects
            .get(&animation)
            .and_then(|obj| obj.property("loops"))
            .map(|property| property.value.to_number_js())
            .filter(|value| value.is_finite())
            .map(|value| {
                if value < 0.0 {
                    -1
                } else if value < 1.0 {
                    1
                } else {
                    value as i64
                }
            })
            .unwrap_or(1)
    }

    fn build_property_timeline(
        &self,
        animation: ObjectId,
        context: &TimelineContext,
    ) -> Option<TimelineNode> {
        let (
            type_name,
            parent,
            target_prop,
            property_prop,
            from_prop,
            to_prop,
            duration,
            loops,
            direction_value,
        ) = {
            let anim = self.objects.get(&animation)?;
            let target_prop = anim.property("target").map(|p| p.value.clone());
            let property_prop = anim
                .property("property")
                .map(|p| p.value.to_js_string())
                .unwrap_or_default();
            let from_prop = anim
                .property("from")
                .map(|p| p.value.clone())
                .unwrap_or(QmlValue::Undefined);
            let to_prop = anim
                .property("to")
                .map(|p| p.value.clone())
                .unwrap_or(QmlValue::Undefined);
            let duration = anim
                .property("duration")
                .map(|p| p.value.to_number_js())
                .filter(|value| value.is_finite() && *value >= 0.0)
                .unwrap_or(250.0);
            let direction_value = anim.property("direction").map(|p| p.value.clone());
            (
                anim.type_name.clone(),
                anim.parent,
                target_prop,
                property_prop,
                from_prop,
                to_prop,
                duration,
                self.animation_loops(animation),
                direction_value,
            )
        };
        let easing = self.read_animation_easing(animation);
        let explicit_target = match target_prop {
            Some(QmlValue::Object(id)) if self.objects.contains_key(&id) => Some(id),
            _ => None,
        };
        let property = if !property_prop.trim().is_empty() {
            property_prop
        } else if let Some(property) = &context.property {
            property.clone()
        } else {
            match type_name.as_str() {
                "RotationAnimation" | "RotationAnimator" => "rotation".to_string(),
                "OpacityAnimator" => "opacity".to_string(),
                "ScaleAnimator" => "scale".to_string(),
                _ => String::new(),
            }
        };
        if property.is_empty() {
            return None;
        }
        let target = explicit_target.or(context.target).or_else(|| {
            let parent = parent?;
            let parent_obj = self.objects.get(&parent)?;
            if matches!(
                parent_obj.builtin,
                BuiltinKind::AnimationGroup | BuiltinKind::Behavior
            ) {
                parent_obj.parent
            } else {
                Some(parent)
            }
        })?;
        if !self.objects.contains_key(&target) {
            return None;
        }
        let direction = match direction_value {
            Some(QmlValue::Number(value)) => value as i32,
            Some(QmlValue::String(name)) => match name.as_str() {
                "Shortest" => 1,
                "Clockwise" => 2,
                "Counterclockwise" => 3,
                _ => 0,
            },
            _ => 0,
        };
        Some(TimelineNode {
            object: animation,
            kind: TimelineKind::Property {
                spec: TimelinePropertySpec {
                    animation,
                    target: Some(target),
                    property,
                    from_prop,
                    to_prop,
                    easing,
                    direction,
                },
                run: None,
            },
            duration,
            elapsed: 0.0,
            loops,
            completed_loops: 0,
            finished: false,
        })
    }

    fn build_pause_timeline(&self, animation: ObjectId) -> TimelineNode {
        let duration = self.animation_duration(animation).max(0.0);
        TimelineNode {
            object: animation,
            kind: TimelineKind::Pause,
            duration,
            elapsed: 0.0,
            loops: self.animation_loops(animation),
            completed_loops: 0,
            finished: false,
        }
    }

    fn build_script_timeline(&self, animation: ObjectId) -> TimelineNode {
        TimelineNode {
            object: animation,
            kind: TimelineKind::Script {
                object: animation,
                executed: false,
            },
            duration: 0.0,
            elapsed: 0.0,
            loops: 1,
            completed_loops: 0,
            finished: false,
        }
    }

    fn build_group_timeline(
        &self,
        group: ObjectId,
        outer_context: &TimelineContext,
    ) -> Option<TimelineNode> {
        let (parallel, loops, children, explicit_target, property_prop, parent) = {
            let obj = self.objects.get(&group)?;
            let explicit_target = match obj.property("target").map(|p| p.value.clone()) {
                Some(QmlValue::Object(id)) if self.objects.contains_key(&id) => Some(id),
                _ => None,
            };
            let property_prop = obj
                .property("property")
                .map(|p| p.value.to_js_string())
                .unwrap_or_default();
            (
                obj.type_name == "ParallelAnimation",
                self.animation_loops(group),
                obj.children.clone(),
                explicit_target,
                property_prop,
                obj.parent,
            )
        };
        let group_property = if !property_prop.trim().is_empty() {
            Some(property_prop)
        } else {
            outer_context.property.clone()
        };
        let group_target = explicit_target.or(outer_context.target).or_else(|| {
            if group_property.is_some() {
                parent
            } else {
                None
            }
        });
        let context = TimelineContext {
            target: group_target,
            property: group_property,
            from_default: outer_context.from_default.clone(),
            to_default: outer_context.to_default.clone(),
        };
        let mut members = Vec::new();
        for child in children {
            let Some(child_obj) = self.objects.get(&child) else {
                continue;
            };
            let child_builtin = child_obj.builtin;
            let child_type = child_obj.type_name.clone();
            if child_builtin == BuiltinKind::AnimationGroup {
                if let Some(node) = self.build_group_timeline(child, &context) {
                    members.push(node);
                }
            } else if child_builtin == BuiltinKind::Animation {
                match child_type.as_str() {
                    "FrameAnimation" => {}
                    "PauseAnimation" => members.push(self.build_pause_timeline(child)),
                    "ScriptAction" => members.push(self.build_script_timeline(child)),
                    _ => {
                        if let Some(node) = self.build_property_timeline(child, &context) {
                            members.push(node);
                        }
                    }
                }
            }
        }
        let kind = if parallel {
            TimelineKind::Parallel { children: members }
        } else {
            TimelineKind::Sequential {
                children: members,
                active: 0,
            }
        };
        Some(TimelineNode {
            object: group,
            kind,
            duration: 0.0,
            elapsed: 0.0,
            loops,
            completed_loops: 0,
            finished: false,
        })
    }

    fn capture_timeline_property_run(
        &self,
        spec: &TimelinePropertySpec,
        context: &TimelineContext,
    ) -> Option<TimelinePropertyRun> {
        let target = spec.target?;
        let current = self
            .get_property(target, &spec.property)
            .unwrap_or(QmlValue::Undefined);
        let from_value = match &spec.from_prop {
            QmlValue::Undefined | QmlValue::Null => context.from_default.clone().unwrap_or(current),
            other => other.clone(),
        };
        let to_value = match &spec.to_prop {
            QmlValue::Undefined | QmlValue::Null => context
                .to_default
                .clone()
                .unwrap_or_else(|| from_value.clone()),
            other => other.clone(),
        };
        let interpolation_to = adjust_rotation_target(&from_value, &to_value, spec.direction);
        Some(TimelinePropertyRun {
            target,
            property: spec.property.clone(),
            from_value,
            to_value,
            interpolation_to,
            easing: spec.easing,
        })
    }

    fn apply_timeline_property(&mut self, run: &TimelinePropertyRun, value: &QmlValue) {
        let previous = self.behavior_bypass;
        self.behavior_bypass = true;
        let _ = self.assign_named_property(run.target, &run.property, value.clone(), false, false);
        self.behavior_bypass = previous;
    }

    fn timeline_effective_duration(&self, node: &TimelineNode) -> f64 {
        let one = match &node.kind {
            TimelineKind::Property { .. } | TimelineKind::Pause => node.duration.max(0.0),
            TimelineKind::Script { .. } => 0.0,
            TimelineKind::Sequential { children, .. } => children
                .iter()
                .map(|child| self.timeline_effective_duration(child))
                .sum(),
            TimelineKind::Parallel { children } => children
                .iter()
                .map(|child| self.timeline_effective_duration(child))
                .fold(0.0f64, f64::max),
        };
        if one <= 0.0 {
            0.0
        } else if node.loops < 0 {
            f64::INFINITY
        } else {
            one * node.loops as f64
        }
    }

    fn execute_script_action(&mut self, object: ObjectId) {
        let source = match self.script_sources.get(&object).cloned() {
            Some(source) => source,
            None => return,
        };
        let scope = self
            .objects
            .get(&object)
            .map(|obj| obj.scope_object)
            .unwrap_or(object);
        let nested = self.js.is_none();
        let mut js = if let Some(js) = self.js.take() {
            js
        } else if let Some(js) = self.js_reentry.take() {
            js
        } else {
            return;
        };
        let previous_reentry = if nested { None } else { self.js_reentry.take() };
        self.js_reentry = js.fork();
        self.scope_stack.push(scope);
        let result = match js.eval(&source, self) {
            Ok(callback @ QmlValue::Function(_)) => js.invoke_callable(self, callback, Vec::new()),
            other => other,
        };
        self.scope_stack.pop();
        if nested {
            self.js_reentry = Some(js);
        } else {
            self.js_reentry = previous_reentry;
            self.js = Some(js);
        }
        if let Err(error) = result {
            self.diagnostics.push(Diagnostic::new(
                Severity::Error,
                format!("ScriptAction failed: {error}"),
            ));
        }
    }

    fn advance_timeline_node(
        &mut self,
        node: &mut TimelineNode,
        dt: f64,
        context: &TimelineContext,
    ) -> (bool, f64) {
        if node.finished {
            return (true, dt);
        }
        let mut remaining = dt.max(0.0);
        let mut guard = 0usize;
        loop {
            guard += 1;
            if guard > 10_000 {
                return (false, 0.0);
            }
            let (one_done, leftover) = self.advance_timeline_once(node, remaining, context);
            if !one_done {
                return (false, 0.0);
            }
            node.completed_loops += 1;
            let more = node.loops < 0 || node.completed_loops < node.loops;
            if !more {
                node.finished = true;
                return (true, leftover);
            }
            if node.loops < 0 && self.timeline_effective_duration(node) <= 0.0 {
                reset_timeline_node_iteration(node);
                return (false, 0.0);
            }
            reset_timeline_node_iteration(node);
            remaining = leftover;
            if remaining <= 0.0 {
                return (false, 0.0);
            }
        }
    }

    fn advance_timeline_once(
        &mut self,
        node: &mut TimelineNode,
        dt: f64,
        context: &TimelineContext,
    ) -> (bool, f64) {
        match &mut node.kind {
            TimelineKind::Pause => {
                let duration = node.duration.max(0.0);
                if duration <= 0.0 {
                    return (true, dt);
                }
                node.elapsed += dt;
                if node.elapsed >= duration {
                    (true, (node.elapsed - duration).max(0.0))
                } else {
                    (false, 0.0)
                }
            }
            TimelineKind::Script { object, executed } => {
                let target = *object;
                if !*executed {
                    *executed = true;
                    self.execute_script_action(target);
                }
                (true, dt)
            }
            TimelineKind::Property { spec, run } => {
                if run.is_none() {
                    let spec_clone = spec.clone();
                    *run = self.capture_timeline_property_run(&spec_clone, context);
                }
                let Some(run_ref) = run.as_ref() else {
                    return (true, dt);
                };
                let duration = node.duration.max(0.0);
                if duration <= 0.0 {
                    let value = run_ref.to_value.clone();
                    self.apply_timeline_property(run_ref, &value);
                    return (true, dt);
                }
                node.elapsed += dt;
                let done = node.elapsed >= duration;
                let progress = if done {
                    1.0
                } else {
                    (node.elapsed / duration).clamp(0.0, 1.0)
                };
                let value = if done {
                    run_ref.to_value.clone()
                } else {
                    let eased = run_ref.easing.ease(progress);
                    interpolate_values(&run_ref.from_value, &run_ref.interpolation_to, eased)
                };
                self.apply_timeline_property(run_ref, &value);
                let leftover = if done {
                    (node.elapsed - duration).max(0.0)
                } else {
                    0.0
                };
                (done, leftover)
            }
            TimelineKind::Sequential { children, active } => {
                if children.is_empty() {
                    return (true, dt);
                }
                let len = children.len();
                let mut remaining = dt;
                let mut guard = 0usize;
                loop {
                    guard += 1;
                    if guard > len * 4 + 16 {
                        return (false, 0.0);
                    }
                    if *active >= len {
                        return (true, remaining);
                    }
                    let index = *active;
                    let child = &mut children[index];
                    if child.finished {
                        *active += 1;
                        continue;
                    }
                    let (done, leftover) = self.advance_timeline_node(child, remaining, context);
                    if !done {
                        return (false, 0.0);
                    }
                    *active += 1;
                    remaining = leftover;
                    if *active >= len {
                        return (true, remaining);
                    }
                    continue;
                }
            }
            TimelineKind::Parallel { children } => {
                if children.is_empty() {
                    return (true, dt);
                }
                let mut all_done = true;
                let mut min_leftover = f64::INFINITY;
                for child in children.iter_mut() {
                    if child.finished {
                        continue;
                    }
                    let (done, leftover) = self.advance_timeline_node(child, dt, context);
                    if done {
                        min_leftover = min_leftover.min(leftover);
                    } else {
                        all_done = false;
                    }
                }
                if all_done {
                    let leftover = if min_leftover.is_finite() {
                        min_leftover
                    } else {
                        dt
                    };
                    (true, leftover)
                } else {
                    (false, 0.0)
                }
            }
        }
    }

    fn start_animation(&mut self, animation_object: ObjectId) {
        let Some(obj) = self.objects.get(&animation_object) else {
            return;
        };
        let type_name = obj.type_name.clone();
        let node = match type_name.as_str() {
            "FrameAnimation" => None,
            "PauseAnimation" => Some(self.build_pause_timeline(animation_object)),
            "ScriptAction" => Some(self.build_script_timeline(animation_object)),
            _ => self.build_property_timeline(animation_object, &TimelineContext::default()),
        };
        match node {
            Some(node) => {
                self.animations.insert(animation_object, node);
            }
            None => {
                self.animations.remove(&animation_object);
            }
        }
    }

    fn start_animation_group(&mut self, group: ObjectId) {
        let Some(mut node) = self.build_group_timeline(group, &TimelineContext::default()) else {
            self.animation_groups.remove(&group);
            return;
        };
        let context = TimelineContext::default();
        let (finished, _) = self.advance_timeline_node(&mut node, 0.0, &context);
        if finished {
            self.pending_signals.push_back(PendingSignal {
                object: group,
                signal: "finished".to_string(),
                args: Vec::new(),
            });
            let previous = self.behavior_bypass;
            self.behavior_bypass = true;
            let _ =
                self.assign_named_property(group, "running", QmlValue::Bool(false), false, false);
            self.behavior_bypass = previous;
            self.animation_groups.remove(&group);
        } else {
            self.animation_groups.insert(group, node);
        }
    }

    fn advance_animations(&mut self, dt: f64) {
        let ids: Vec<ObjectId> = self.animations.keys().copied().collect();
        for animation in ids {
            if !self.objects.contains_key(&animation) {
                self.animations.remove(&animation);
                continue;
            }
            if !self.read_bool_property(animation, "running") {
                self.animations.remove(&animation);
                continue;
            }
            if self.read_bool_property(animation, "paused") {
                continue;
            }
            let Some(mut node) = self.animations.get(&animation).cloned() else {
                continue;
            };
            let context = TimelineContext::default();
            let (finished, _) = self.advance_timeline_node(&mut node, dt, &context);
            if finished {
                self.animations.remove(&animation);
                self.pending_signals.push_back(PendingSignal {
                    object: animation,
                    signal: "finished".to_string(),
                    args: Vec::new(),
                });
                let previous = self.behavior_bypass;
                self.behavior_bypass = true;
                let _ = self.assign_named_property(
                    animation,
                    "running",
                    QmlValue::Bool(false),
                    false,
                    false,
                );
                self.behavior_bypass = previous;
            } else {
                self.animations.insert(animation, node);
            }
        }
    }

    fn advance_animation_groups(&mut self, dt: f64) {
        let ids: Vec<ObjectId> = self.animation_groups.keys().copied().collect();
        for group in ids {
            if !self.objects.contains_key(&group) {
                self.animation_groups.remove(&group);
                continue;
            }
            if !self.read_bool_property(group, "running") {
                self.animation_groups.remove(&group);
                continue;
            }
            if self.read_bool_property(group, "paused") {
                continue;
            }
            let Some(mut node) = self.animation_groups.get(&group).cloned() else {
                continue;
            };
            let context = TimelineContext::default();
            let (finished, _) = self.advance_timeline_node(&mut node, dt, &context);
            if finished {
                self.animation_groups.remove(&group);
                self.pending_signals.push_back(PendingSignal {
                    object: group,
                    signal: "finished".to_string(),
                    args: Vec::new(),
                });
                let previous = self.behavior_bypass;
                self.behavior_bypass = true;
                let _ = self.assign_named_property(
                    group,
                    "running",
                    QmlValue::Bool(false),
                    false,
                    false,
                );
                self.behavior_bypass = previous;
            } else {
                self.animation_groups.insert(group, node);
            }
        }
    }

    fn advance_frame_animations(&mut self, dt: f64) {
        if dt <= 0.0 {
            return;
        }
        let ids: Vec<ObjectId> = self
            .objects
            .values()
            .filter(|obj| {
                obj.builtin == BuiltinKind::Animation
                    && obj.type_name == "FrameAnimation"
                    && !obj.destroyed
            })
            .map(|obj| obj.id)
            .collect();
        let frame_time = dt / 1000.0;
        for object in ids {
            if !self.read_bool_property(object, "running")
                || self.read_bool_property(object, "paused")
            {
                continue;
            }
            let elapsed = *self.frame_elapsed.get(&object).unwrap_or(&0.0) + frame_time;
            self.frame_elapsed.insert(object, elapsed);
            let previous = self.behavior_bypass;
            self.behavior_bypass = true;
            let _ = self.assign_named_property(
                object,
                "frameTime",
                QmlValue::Number(frame_time),
                false,
                false,
            );
            let _ = self.assign_named_property(
                object,
                "smoothFrameTime",
                QmlValue::Number(frame_time),
                false,
                false,
            );
            let _ = self.assign_named_property(
                object,
                "elapsedTime",
                QmlValue::Number(elapsed),
                false,
                false,
            );
            self.behavior_bypass = previous;
            // The FrameAnimation object itself is the changed node; its
            // handlers typically drive visuals elsewhere, and those
            // property writes record their own precise stamps.
            self.note_object_dirty(object);
            self.pending_signals.push_back(PendingSignal {
                object,
                signal: "triggered".to_string(),
                args: Vec::new(),
            });
        }
    }

    fn advance_behaviors(&mut self, dt: f64) {
        let keys: Vec<PropertyId> = self.behaviors_running.keys().copied().collect();
        for property in keys {
            let Some(mut state) = self.behaviors_running.remove(&property) else {
                continue;
            };
            if !self.objects.contains_key(&property.object) {
                continue;
            }
            let (finished, _) = self.advance_timeline_node(&mut state.node, dt, &state.context);
            if finished {
                let previous = self.behavior_bypass;
                self.behavior_bypass = true;
                let _ = self.assign_property_id(property, state.to_value.clone(), false, false);
                self.behavior_bypass = previous;
            } else {
                self.behaviors_running.insert(property, state);
            }
        }
    }

    pub(crate) fn enqueue_container(&mut self, object: ObjectId) {
        if !self.objects.contains_key(&object) {
            return;
        }
        if self.pending_container_set.insert(object) {
            self.pending_containers.push_back(object);
        }
    }

    fn update_container(&mut self, object: ObjectId) {
        let Some(builtin) = self.objects.get(&object).map(|obj| obj.builtin) else {
            return;
        };
        match builtin {
            BuiltinKind::Loader => self.update_loader_container(object),
            BuiltinKind::Repeater | BuiltinKind::Instantiator => self.rebuild_instances(object),
            BuiltinKind::ListView | BuiltinKind::GridView => {
                self.rebuild_instances(object);
                self.update_view_extras(object);
                self.sync_view_selection(object);
                self.geometry_dirty = true;
            }
            BuiltinKind::AnimationGroup => {
                if self.read_bool_property(object, "running") {
                    self.start_animation_group(object);
                } else {
                    self.animation_groups.remove(&object);
                }
            }
            BuiltinKind::Layout => {
                self.geometry_dirty = true;
            }
            _ => {}
        }
    }

    pub(crate) fn set_container_property(&mut self, object: ObjectId, name: &str, value: QmlValue) {
        let is_loader = self
            .objects
            .get(&object)
            .is_some_and(|obj| obj.builtin == BuiltinKind::Loader);
        let previous_object = if name == "item" && is_loader {
            self.property_id(object, "item")
                .and_then(|pid| self.read_property_raw(pid))
                .and_then(|value| value.as_object())
        } else {
            None
        };
        let new_item = if name == "item" && is_loader {
            value.as_object()
        } else {
            None
        };
        if let Some(pid) = self.property_id(object, name) {
            let _ = self.assign_property_id(pid, value, true, false);
        } else if let Some(obj) = self.objects.get_mut(&object) {
            let previous = obj.dynamic_properties.get(name).cloned();
            obj.dynamic_properties
                .insert(name.to_string(), value.clone());
            self.index_video_slot_write(object, name, &value);
            if previous.as_ref() != Some(&value) {
                self.note_object_dirty(object);
            }
        }
        if let Some(new_item) = new_item {
            if previous_object != Some(new_item)
                && self
                    .objects
                    .get(&new_item)
                    .is_some_and(|item| !item.destroyed)
            {
                let _ = self.emit_signal(object, "loaded", Vec::new());
            }
        }
    }

    fn component_template_of(&self, component: ObjectId) -> Option<ObjectDecl> {
        let obj = self.objects.get(&component)?;
        if obj.builtin != BuiltinKind::Component {
            return None;
        }
        obj.component_template
            .as_ref()
            .map(|template| template.as_ref().clone())
    }

    pub(crate) fn rebuild_loader(&mut self, loader: ObjectId) {
        let Some(obj) = self.objects.get(&loader) else {
            return;
        };
        let active = obj
            .property("active")
            .map(|property| property.value.is_truthy())
            .unwrap_or(true);
        let source = obj
            .property("source")
            .map(|property| property.value.to_js_string())
            .unwrap_or_default();
        let source_component = match obj.property("sourceComponent").map(|p| p.value.clone()) {
            Some(QmlValue::Object(id)) => Some(id),
            _ => None,
        };
        if let Some(Some(old)) = self.loader_items.remove(&loader) {
            if old != loader && self.objects.contains_key(&old) {
                self.destroy_object(old);
            }
        }
        if !active {
            self.set_container_property(loader, "item", QmlValue::Null);
            self.set_container_property(loader, "status", QmlValue::Number(0.0));
            self.set_container_property(loader, "progress", QmlValue::Number(0.0));
            self.loader_items.insert(loader, None);
            return;
        }
        let mut status = 0.0;
        let mut item = None;
        if let Some(component) = source_component {
            match self.create_object_from_component(component, Some(loader), None) {
                Ok(created) => {
                    item = Some(created);
                    status = 1.0;
                }
                Err(error) => {
                    status = 3.0;
                    self.diagnostics.push(
                        Diagnostic::new(
                            Severity::Error,
                            format!("Loader failed to create sourceComponent: {error}"),
                        )
                        .with_object(loader),
                    );
                }
            }
        } else if !source.trim().is_empty() {
            let scope = self.objects.get(&loader).map(|obj| obj.scope);
            let path = scope
                .and_then(|scope| self.scope_imports.get(&scope))
                .map(|imports| imports.resolve_source(source.trim()));
            match path {
                Some(path) if path.is_file() => {
                    let lexical_scope = self.objects.get(&loader).map(|obj| obj.scope);
                    match self.instantiate_file_component_with_scope(
                        &path,
                        Some(loader),
                        lexical_scope,
                    ) {
                        Ok(created) => {
                            item = Some(created);
                            status = 1.0;
                        }
                        Err(error) => {
                            status = 3.0;
                            self.diagnostics.push(
                                Diagnostic::new(
                                    Severity::Error,
                                    format!("Loader failed to load '{}': {error}", path.display()),
                                )
                                .with_object(loader),
                            );
                        }
                    }
                }
                Some(path) => {
                    status = 3.0;
                    self.diagnostics.push(
                        Diagnostic::new(
                            Severity::Error,
                            format!("Loader source '{}' does not exist", path.display()),
                        )
                        .with_object(loader),
                    );
                }
                None => status = 3.0,
            }
        }
        if let Some(created) = item {
            self.set_container_property(loader, "item", QmlValue::Object(created));
            self.set_container_property(loader, "status", QmlValue::Number(status));
            self.set_container_property(loader, "progress", QmlValue::Number(1.0));
        } else {
            self.set_container_property(loader, "item", QmlValue::Null);
            self.set_container_property(loader, "status", QmlValue::Number(status));
            self.set_container_property(loader, "progress", QmlValue::Number(0.0));
        }
        self.loader_items.insert(loader, item);
    }

    fn push_model_values_specs(values: &[QmlValue], specs: &mut Vec<ModelSpec>) {
        let base = specs.len();
        for (offset, value) in values.iter().enumerate() {
            let roles = match value {
                QmlValue::Map(row) => row.clone(),
                _ => BTreeMap::new(),
            };
            specs.push(ModelSpec {
                index: base + offset,
                model_data: value.clone(),
                roles,
            });
        }
    }

    fn push_map_model_specs(map: &BTreeMap<String, QmlValue>, specs: &mut Vec<ModelSpec>) {
        let values = map
            .get("values")
            .or_else(|| map.get("items"))
            .and_then(|value| value.as_array())
            .map(|values| values.to_vec());
        if let Some(values) = values {
            Self::push_model_values_specs(&values, specs);
        } else if let Some(count) = map.get("count").and_then(QmlValue::as_f64) {
            let count = count.trunc().max(0.0) as usize;
            for index in 0..count {
                specs.push(ModelSpec {
                    index,
                    model_data: QmlValue::Number(index as f64),
                    roles: BTreeMap::new(),
                });
            }
        } else {
            let index = specs.len();
            specs.push(ModelSpec {
                index,
                model_data: QmlValue::Map(map.clone()),
                roles: map.clone(),
            });
        }
    }

    fn model_specs(&self, model: &QmlValue) -> Vec<ModelSpec> {
        let mut specs = Vec::new();
        match model {
            QmlValue::Number(value) if value.is_finite() => {
                let count = value.trunc().max(0.0).min(usize::MAX as f64) as usize;
                for index in 0..count {
                    specs.push(ModelSpec {
                        index,
                        model_data: QmlValue::Number(index as f64),
                        roles: BTreeMap::new(),
                    });
                }
            }
            QmlValue::Array(values) => {
                for (index, value) in values.iter().enumerate() {
                    specs.push(ModelSpec {
                        index,
                        model_data: value.clone(),
                        roles: BTreeMap::new(),
                    });
                }
            }
            QmlValue::Object(id) => {
                let Some(obj) = self.objects.get(id) else {
                    return specs;
                };
                if obj.builtin == BuiltinKind::ListModel {
                    let rows = self.model_rows.get(id).cloned().unwrap_or_default();
                    for (index, row) in rows.into_iter().enumerate() {
                        specs.push(ModelSpec {
                            index,
                            model_data: QmlValue::Map(row.clone()),
                            roles: row,
                        });
                    }
                } else {
                    let values = obj
                        .property("values")
                        .or_else(|| obj.property("items"))
                        .map(|property| property.value.clone())
                        .or_else(|| {
                            obj.dynamic_properties
                                .get("values")
                                .or_else(|| obj.dynamic_properties.get("items"))
                                .cloned()
                        });
                    if let Some(QmlValue::Array(values)) = values {
                        Self::push_model_values_specs(&values, &mut specs);
                    } else if let Some(count) = obj
                        .property("count")
                        .and_then(|property| property.value.as_f64())
                    {
                        let count = count.trunc().max(0.0) as usize;
                        for index in 0..count {
                            specs.push(ModelSpec {
                                index,
                                model_data: QmlValue::Number(index as f64),
                                roles: BTreeMap::new(),
                            });
                        }
                    }
                }
            }
            QmlValue::Map(map) => {
                Self::push_map_model_specs(map, &mut specs);
            }
            _ => {}
        }
        specs
    }

    fn delegate_component(&self, container: ObjectId) -> Option<ObjectId> {
        let obj = self.objects.get(&container)?;
        match obj.property("delegate").map(|p| p.value.clone()) {
            Some(QmlValue::Object(id))
                if self
                    .objects
                    .get(&id)
                    .is_some_and(|obj| obj.builtin == BuiltinKind::Component) =>
            {
                Some(id)
            }
            _ => None,
        }
    }

    fn delegate_model_map(spec: &ModelSpec) -> QmlValue {
        let mut map = spec.roles.clone();
        map.insert("modelData".to_string(), spec.model_data.clone());
        map.insert("index".to_string(), QmlValue::Number(spec.index as f64));
        QmlValue::Map(map)
    }

    fn set_delegate_property(&mut self, item: ObjectId, name: &str, value: QmlValue, force: bool) {
        if self.objects.get(&item).is_none_or(|obj| obj.destroyed) {
            return;
        }
        let pid = if let Some(pid) = self.property_id(item, name) {
            Some(pid)
        } else {
            let Some(obj) = self.objects.get_mut(&item) else {
                return;
            };
            obj.dynamic_properties.remove(name);
            Some(obj.add_property(
                name.to_string(),
                PropertyKind::Var,
                QmlValue::Undefined,
                false,
                false,
                None,
            ))
        };
        let Some(pid) = pid else { return };
        let has_binding = self.target_bindings.contains_key(&pid);
        let break_binding = force || !has_binding;
        let _ = self.assign_property_id(pid, value, break_binding, false);
    }

    fn update_delegate_model(
        &mut self,
        item: ObjectId,
        spec: &ModelSpec,
        old_roles: &[String],
    ) -> Vec<String> {
        for role in old_roles {
            if !spec.roles.contains_key(role) {
                self.set_delegate_property(item, role, QmlValue::Undefined, false);
            }
        }
        self.set_delegate_property(item, "index", QmlValue::Number(spec.index as f64), true);
        self.set_delegate_property(item, "modelData", spec.model_data.clone(), true);
        self.set_delegate_property(item, "model", Self::delegate_model_map(spec), true);
        let mut roles = Vec::new();
        for (role, value) in &spec.roles {
            if role == "index" || role == "modelData" || role == "model" {
                continue;
            }
            self.set_delegate_property(item, role, value.clone(), false);
            roles.push(role.clone());
        }
        self.rebind_subtree_bindings(item);
        roles
    }

    fn subtree_objects(&self, root: ObjectId) -> Vec<ObjectId> {
        let mut out = Vec::new();
        let mut stack = vec![root];
        let mut seen = HashSet::new();
        while let Some(id) = stack.pop() {
            if !seen.insert(id) {
                continue;
            }
            let Some(obj) = self.objects.get(&id) else {
                continue;
            };
            if obj.destroyed {
                continue;
            }
            out.push(id);
            stack.extend(obj.children.iter().copied());
        }
        out
    }

    fn rebind_subtree_bindings(&mut self, root: ObjectId) {
        let objects: HashSet<ObjectId> = self.subtree_objects(root).into_iter().collect();
        if objects.is_empty() {
            return;
        }
        let bids: Vec<BindingId> = self
            .bindings
            .iter()
            .filter(|(_, binding)| objects.contains(&binding.target.object))
            .map(|(id, _)| *id)
            .collect();
        for bid in bids {
            self.enqueue_dirty(bid);
        }
    }

    fn instantiate_delegate_component(
        &mut self,
        component_id: ObjectId,
        parent: ObjectId,
    ) -> Result<ObjectId, LoadError> {
        let template =
            self.component_template_of(component_id)
                .ok_or_else(|| LoadError::Unsupported {
                    what: "container delegate has no template".to_string(),
                    line: 0,
                })?;
        let lexical_scope = self.objects.get(&component_id).map(|obj| obj.scope);
        let imports = lexical_scope
            .and_then(|scope| self.scope_imports.get(&scope).cloned())
            .unwrap_or_default();
        self.instantiate_component_with_imports(&template, Some(parent), lexical_scope, imports)
    }

    fn rebuild_instances(&mut self, container: ObjectId) {
        let Some((model, component, type_name)) = self.objects.get(&container).map(|obj| {
            (
                obj.property("model")
                    .map(|property| property.value.clone())
                    .unwrap_or(QmlValue::Undefined),
                self.delegate_component(container),
                obj.type_name.clone(),
            )
        }) else {
            return;
        };
        let specs = self.model_specs(&model);
        let previous_component = self.container_component.get(&container).copied().flatten();
        let old_instances = self
            .container_instances
            .remove(&container)
            .unwrap_or_default();
        let reuse = component.is_some() && previous_component == component;
        let mut old_instances = old_instances;
        if !reuse {
            for item in old_instances.drain(..) {
                if item != container && self.objects.contains_key(&item) {
                    self.destroy_object(item);
                }
            }
        }
        let mut items: Vec<ObjectId> = Vec::new();
        let old_roles = self
            .container_roles
            .get(&container)
            .cloned()
            .unwrap_or_default();
        let mut all_roles = BTreeSet::new();
        for spec in &specs {
            for role in spec.roles.keys() {
                if role != "index" && role != "modelData" && role != "model" {
                    all_roles.insert(role.clone());
                }
            }
        }
        let new_roles: Vec<String> = all_roles.into_iter().collect();
        if let Some(component_id) = component {
            let parent = if matches!(
                self.objects.get(&container).map(|obj| obj.builtin),
                Some(BuiltinKind::ListView | BuiltinKind::GridView)
            ) {
                container
            } else {
                self.objects
                    .get(&container)
                    .and_then(|obj| obj.parent)
                    .unwrap_or(container)
            };
            for spec in &specs {
                let existing = old_instances.get(spec.index).copied().filter(|id| {
                    *id != container && self.objects.get(id).is_some_and(|item| !item.destroyed)
                });
                let item = match existing {
                    Some(item) => item,
                    None => match self.instantiate_delegate_component(component_id, parent) {
                        Ok(item) => item,
                        Err(error) => {
                            self.diagnostics.push(
                                Diagnostic::new(
                                    Severity::Error,
                                    format!("container delegate failed to instantiate: {error}"),
                                )
                                .with_object(container),
                            );
                            continue;
                        }
                    },
                };
                self.update_delegate_model(item, spec, &old_roles);
                items.push(item);
            }
            let keep: HashSet<ObjectId> = items.iter().copied().collect();
            for old in old_instances {
                if !keep.contains(&old) && old != container && self.objects.contains_key(&old) {
                    self.destroy_object(old);
                }
            }
        } else {
            for old in old_instances {
                if old != container && self.objects.contains_key(&old) {
                    self.destroy_object(old);
                }
            }
        }
        let count = items.len();
        self.container_instances.insert(container, items.clone());
        self.container_component.insert(container, component);
        if !new_roles.is_empty() {
            self.container_roles.insert(container, new_roles);
        } else {
            self.container_roles.remove(&container);
        }
        self.set_container_property(container, "count", QmlValue::Number(count as f64));
        if type_name == "Variants" {
            let instances = items
                .iter()
                .map(|id| QmlValue::Object(*id))
                .collect::<Vec<_>>();
            self.set_container_property(container, "instances", QmlValue::Array(instances));
        }
        if matches!(
            self.objects.get(&container).map(|obj| obj.builtin),
            Some(BuiltinKind::ListView | BuiltinKind::GridView)
        ) {
            let current = self
                .get_property(container, "currentIndex")
                .ok()
                .and_then(|value| value.as_f64())
                .map(|value| value as i64)
                .unwrap_or(-1);
            if count > 0 && current < 0 {
                self.set_container_property(container, "currentIndex", QmlValue::Number(0.0));
            }
        }
    }

    fn instantiate_component_at(
        &mut self,
        component_id: ObjectId,
        parent: ObjectId,
    ) -> Option<ObjectId> {
        self.instantiate_delegate_component(component_id, parent)
            .ok()
    }

    fn read_component_property(&self, object: ObjectId, property: &str) -> Option<ObjectId> {
        let raw = self.get_property(object, property).ok()?;
        match raw {
            QmlValue::Object(id)
                if self
                    .objects
                    .get(&id)
                    .is_some_and(|obj| obj.builtin == BuiltinKind::Component) =>
            {
                Some(id)
            }
            _ => None,
        }
    }

    fn update_view_single_extra(
        &mut self,
        view: ObjectId,
        property: &str,
        item_property: &str,
        store: bool,
    ) {
        let component = self.read_component_property(view, property);
        let old = if store {
            self.view_header_instances.get(&view).copied().flatten()
        } else {
            self.view_footer_instances.get(&view).copied().flatten()
        };
        if let Some(old) = old {
            if old != view && self.objects.contains_key(&old) {
                self.destroy_object(old);
            }
        }
        let mut created = None;
        let mut owned = false;
        if let Some(component) = component {
            created = self.instantiate_component_at(component, view);
            owned = created.is_some();
        } else if let Ok(QmlValue::Object(id)) = self.get_property(view, property) {
            if self
                .objects
                .get(&id)
                .is_some_and(|obj| obj.builtin != BuiltinKind::Component)
            {
                created = Some(id);
            }
        }
        let stored = if owned { created } else { None };
        if store {
            self.view_header_instances.insert(view, stored);
        } else {
            self.view_footer_instances.insert(view, stored);
        }
        let value = created.map(QmlValue::Object).unwrap_or(QmlValue::Null);
        self.set_container_property(view, item_property, value);
    }

    fn view_section_config(&self, view: ObjectId) -> Option<(String, ObjectId, i64)> {
        let group = self
            .group_objects
            .get(&(view, "section".to_string()))
            .copied()?;
        let property = match self.get_property(group, "property").ok()? {
            QmlValue::String(text) if !text.is_empty() => text,
            _ => return None,
        };
        let delegate = match self.get_property(group, "delegate").ok()? {
            QmlValue::Object(id)
                if self
                    .objects
                    .get(&id)
                    .is_some_and(|obj| obj.builtin == BuiltinKind::Component) =>
            {
                id
            }
            _ => return None,
        };
        let criteria = self
            .get_property(group, "criteria")
            .ok()
            .and_then(|value| value.as_f64())
            .map(|value| value as i64)
            .unwrap_or(0);
        Some((property, delegate, criteria))
    }

    fn section_label_for_spec(spec: &ModelSpec, property: &str, criteria: i64) -> Option<String> {
        let value = spec
            .roles
            .get(property)
            .cloned()
            .or_else(|| match &spec.model_data {
                QmlValue::Map(map) => map.get(property).cloned(),
                _ => None,
            })?;
        let mut label = match value {
            QmlValue::Undefined | QmlValue::Null => return None,
            other => other.to_js_string(),
        };
        if criteria == 1 {
            label = label
                .chars()
                .next()
                .map(|ch| ch.to_string())
                .unwrap_or_default();
        } else if criteria == 2 {
            label.clear();
        }
        Some(label)
    }

    fn update_view_extras(&mut self, view: ObjectId) {
        self.update_view_single_extra(view, "header", "headerItem", true);
        self.update_view_single_extra(view, "footer", "footerItem", false);
        let old_sections = self
            .view_section_instances
            .remove(&view)
            .unwrap_or_default();
        for section in old_sections {
            if section != view && self.objects.contains_key(&section) {
                self.destroy_object(section);
            }
        }
        let Some((property, delegate_component, criteria)) = self.view_section_config(view) else {
            return;
        };
        let model = self
            .get_property(view, "model")
            .unwrap_or(QmlValue::Undefined);
        let specs = self.model_specs(&model);
        let mut sections = Vec::new();
        let mut previous: Option<String> = None;
        let mut labels: Vec<Option<String>> = Vec::with_capacity(specs.len());
        for spec in &specs {
            let label = Self::section_label_for_spec(spec, &property, criteria);
            labels.push(label.clone());
            if label.is_some() && label != previous {
                if let Some(section_item) = self.instantiate_component_at(delegate_component, view)
                {
                    let label_value = QmlValue::String(label.clone().unwrap_or_default());
                    self.set_delegate_property(section_item, "section", label_value.clone(), true);
                    self.set_delegate_property(
                        section_item,
                        "index",
                        QmlValue::Number(spec.index as f64),
                        true,
                    );
                    sections.push(section_item);
                }
            }
            previous = label;
        }
        self.view_section_instances.insert(view, sections);
        let delegates = self
            .container_instances
            .get(&view)
            .cloned()
            .unwrap_or_default();
        for (index, item) in delegates.into_iter().enumerate() {
            if let Some(label) = labels.get(index).cloned().flatten() {
                self.set_delegate_property(item, "section", QmlValue::String(label), true);
            }
        }
        self.rebind_subtree_bindings(view);
    }

    fn sync_view_selection(&mut self, view: ObjectId) {
        if !self.view_syncing.insert(view) {
            return;
        }
        if !self.objects.contains_key(&view) {
            self.view_syncing.remove(&view);
            return;
        }
        let items = self
            .container_instances
            .get(&view)
            .cloned()
            .unwrap_or_default();
        let count = items.len() as i64;
        let mut current = self
            .get_property(view, "currentIndex")
            .ok()
            .and_then(|value| value.as_f64())
            .map(|value| value as i64)
            .unwrap_or(-1);
        if count <= 0 {
            current = -1;
        } else if current >= count {
            current = count - 1;
        }
        let stored = self
            .get_property(view, "currentIndex")
            .ok()
            .and_then(|value| value.as_f64())
            .map(|value| value as i64)
            .unwrap_or(-1);
        if stored != current {
            self.set_container_property(view, "currentIndex", QmlValue::Number(current as f64));
        }
        let current_item = if current >= 0 {
            items
                .get(current as usize)
                .copied()
                .filter(|id| self.objects.get(id).is_some_and(|obj| !obj.destroyed))
                .map(QmlValue::Object)
                .unwrap_or(QmlValue::Null)
        } else {
            QmlValue::Null
        };
        let old_item = self
            .get_property(view, "currentItem")
            .unwrap_or(QmlValue::Null);
        if !values_equal(&old_item, &current_item) {
            self.set_container_property(view, "currentItem", current_item);
        }
        if let Some((property, _component, criteria)) = self.view_section_config(view) {
            let model = self
                .get_property(view, "model")
                .unwrap_or(QmlValue::Undefined);
            let specs = self.model_specs(&model);
            let section = if current >= 0 {
                specs
                    .get(current as usize)
                    .and_then(|spec| Self::section_label_for_spec(spec, &property, criteria))
                    .map(QmlValue::String)
                    .unwrap_or(QmlValue::String(String::new()))
            } else {
                QmlValue::String(String::new())
            };
            let old_section = self
                .get_property(view, "currentSection")
                .unwrap_or(QmlValue::String(String::new()));
            if !values_equal(&old_section, &section) {
                self.set_container_property(view, "currentSection", section);
            }
        }
        self.view_syncing.remove(&view);
    }

    fn sync_containers_after_instance_loss(&mut self, containers: Vec<ObjectId>) {
        for container in containers {
            if !self.objects.contains_key(&container) {
                continue;
            }
            let items = self
                .container_instances
                .get(&container)
                .cloned()
                .unwrap_or_default();
            let live: Vec<ObjectId> = items
                .into_iter()
                .filter(|id| {
                    *id != container && self.objects.get(id).is_some_and(|obj| !obj.destroyed)
                })
                .collect();
            let count = live.len();
            self.container_instances.insert(container, live.clone());
            self.set_container_property(container, "count", QmlValue::Number(count as f64));
            let type_name = self
                .objects
                .get(&container)
                .map(|obj| obj.type_name.clone())
                .unwrap_or_default();
            if type_name == "Variants" {
                let instances = live
                    .iter()
                    .map(|id| QmlValue::Object(*id))
                    .collect::<Vec<_>>();
                self.set_container_property(container, "instances", QmlValue::Array(instances));
            }
            if matches!(
                self.objects.get(&container).map(|obj| obj.builtin),
                Some(BuiltinKind::ListView | BuiltinKind::GridView)
            ) {
                self.sync_view_selection(container);
                self.geometry_dirty = true;
            }
        }
    }

    fn container_item_at(&self, container: ObjectId, index: i64) -> QmlValue {
        if index < 0 {
            return QmlValue::Null;
        }
        self.container_instances
            .get(&container)
            .and_then(|items| items.get(index as usize).copied())
            .map(QmlValue::Object)
            .unwrap_or(QmlValue::Null)
    }

    fn notify_model_changed(&mut self, model: ObjectId) {
        let containers: Vec<ObjectId> = self
            .objects
            .values()
            .filter(|obj| {
                matches!(
                    obj.builtin,
                    BuiltinKind::Repeater
                        | BuiltinKind::Instantiator
                        | BuiltinKind::ListView
                        | BuiltinKind::GridView
                ) && obj
                    .property("model")
                    .is_some_and(|property| property.value.as_object() == Some(model))
            })
            .map(|obj| obj.id)
            .collect();
        for container in containers {
            self.enqueue_container(container);
        }
    }

    fn list_model_rows(&self, model: ObjectId) -> Vec<BTreeMap<String, QmlValue>> {
        self.model_rows.get(&model).cloned().unwrap_or_default()
    }

    fn compute_list_model_roles(rows: &[BTreeMap<String, QmlValue>]) -> Vec<String> {
        let mut roles = BTreeSet::new();
        for row in rows {
            for role in row.keys() {
                roles.insert(role.clone());
            }
        }
        roles.into_iter().collect()
    }

    fn sync_list_model_count(&mut self, model: ObjectId) {
        let rows = self.model_rows.get(&model).cloned().unwrap_or_default();
        let count = rows.len();
        let new_roles = Self::compute_list_model_roles(&rows);
        let old_roles = self
            .list_model_roles
            .get(&model)
            .cloned()
            .unwrap_or_default();
        if new_roles != old_roles {
            self.list_model_roles.insert(model, new_roles);
            let dynamic = self
                .get_property(model, "dynamicRoles")
                .ok()
                .is_some_and(|value| value.is_truthy());
            if !dynamic && self.property_id(model, "dynamicRoles").is_some() {
                let _ = self.set_container_property(model, "dynamicRoles", QmlValue::Bool(true));
            } else {
                let _ = self.emit_signal(model, "dynamicRolesChanged", Vec::new());
            }
        }
        let old_count = self
            .get_property(model, "count")
            .ok()
            .and_then(|value| value.as_f64())
            .map(|value| value as i64)
            .unwrap_or(-1);
        if old_count != count as i64 {
            self.set_container_property(model, "count", QmlValue::Number(count as f64));
        }
        self.notify_model_changed(model);
    }

    fn list_model_value_map(&self, value: &QmlValue) -> Option<BTreeMap<String, QmlValue>> {
        match value {
            QmlValue::Map(map) => Some(map.clone()),
            QmlValue::Object(id) => {
                let obj = self.objects.get(id)?;
                let mut map = BTreeMap::new();
                for property in &obj.properties {
                    map.insert(property.name.clone(), property.value.clone());
                }
                for (name, value) in &obj.dynamic_properties {
                    map.entry(name.clone()).or_insert_with(|| value.clone());
                }
                Some(map)
            }
            _ => None,
        }
    }

    fn emit_list_model_data_changed(&mut self, model: ObjectId, index: i64, role: &str) {
        let _ = self.emit_signal(
            model,
            "dataChanged",
            vec![
                QmlValue::Number(index as f64),
                QmlValue::String(role.to_string()),
            ],
        );
    }

    fn list_model_method(
        &mut self,
        model: ObjectId,
        name: &str,
        args: &[QmlValue],
    ) -> Option<Result<QmlValue, JsError>> {
        match name {
            "append" => {
                let data = args
                    .first()
                    .and_then(|value| self.list_model_value_map(value));
                let Some(data) = data else {
                    return Some(Err(JsError::new("ListModel.append expects an object")));
                };
                let rows = self.model_rows.entry(model).or_default();
                rows.push(data);
                let index = rows.len() as i64 - 1;
                self.sync_list_model_count(model);
                self.emit_list_model_data_changed(model, index, "");
                Some(Ok(QmlValue::Undefined))
            }
            "insert" => {
                let index = args
                    .first()
                    .and_then(QmlValue::as_f64)
                    .map(|value| value.trunc().max(0.0) as usize)
                    .unwrap_or(0);
                let data = args
                    .get(1)
                    .and_then(|value| self.list_model_value_map(value));
                let Some(data) = data else {
                    return Some(Err(JsError::new("ListModel.insert expects an object")));
                };
                let rows = self.model_rows.entry(model).or_default();
                let index = index.min(rows.len());
                rows.insert(index, data);
                self.sync_list_model_count(model);
                self.emit_list_model_data_changed(model, index as i64, "");
                Some(Ok(QmlValue::Undefined))
            }
            "remove" => {
                let index = args
                    .first()
                    .and_then(QmlValue::as_f64)
                    .map(|value| value.trunc().max(0.0) as usize)
                    .unwrap_or(0);
                let remove_count = args
                    .get(1)
                    .and_then(QmlValue::as_f64)
                    .map(|value| value.trunc().max(0.0) as usize)
                    .unwrap_or(1);
                {
                    let rows = self.model_rows.entry(model).or_default();
                    if index < rows.len() && remove_count > 0 {
                        let end = (index + remove_count).min(rows.len());
                        rows.drain(index..end);
                    }
                }
                self.sync_list_model_count(model);
                self.emit_list_model_data_changed(model, index as i64, "");
                Some(Ok(QmlValue::Undefined))
            }
            "move" => {
                let from = args
                    .first()
                    .and_then(QmlValue::as_f64)
                    .map(|value| value.trunc().max(0.0) as usize)
                    .unwrap_or(0);
                let to = args
                    .get(1)
                    .and_then(QmlValue::as_f64)
                    .map(|value| value.trunc().max(0.0) as usize)
                    .unwrap_or(0);
                let count = args
                    .get(2)
                    .and_then(QmlValue::as_f64)
                    .map(|value| value.trunc().max(0.0) as usize)
                    .unwrap_or(1);
                {
                    let rows = self.model_rows.entry(model).or_default();
                    if from < rows.len() && count > 0 {
                        let end = (from + count).min(rows.len());
                        let moved: Vec<_> = rows.drain(from..end).collect();
                        let target = to.min(rows.len());
                        rows.splice(target..target, moved);
                    }
                }
                self.sync_list_model_count(model);
                self.emit_list_model_data_changed(model, to as i64, "");
                Some(Ok(QmlValue::Undefined))
            }
            "get" => {
                let index = args
                    .first()
                    .and_then(QmlValue::as_f64)
                    .map(|value| value.trunc() as i64)
                    .unwrap_or(-1);
                if index < 0 {
                    return Some(Ok(QmlValue::Undefined));
                }
                let rows = self.list_model_rows(model);
                Some(Ok(rows
                    .get(index as usize)
                    .cloned()
                    .map(QmlValue::Map)
                    .unwrap_or(QmlValue::Undefined)))
            }
            "getProperty" => {
                let index = args
                    .first()
                    .and_then(QmlValue::as_f64)
                    .map(|value| value.trunc() as i64)
                    .unwrap_or(-1);
                let role = args.get(1).map(QmlValue::to_js_string).unwrap_or_default();
                let rows = self.list_model_rows(model);
                let value = if index >= 0 && !role.is_empty() {
                    rows.get(index as usize)
                        .and_then(|row| row.get(&role).cloned())
                        .unwrap_or(QmlValue::Undefined)
                } else {
                    QmlValue::Undefined
                };
                Some(Ok(value))
            }
            "set" => {
                let index = args
                    .first()
                    .and_then(QmlValue::as_f64)
                    .map(|value| value.trunc().max(0.0) as usize)
                    .unwrap_or(usize::MAX);
                let data = args
                    .get(1)
                    .and_then(|value| self.list_model_value_map(value));
                let Some(data) = data else {
                    return Some(Err(JsError::new("ListModel.set expects an object")));
                };
                {
                    let rows = self.model_rows.entry(model).or_default();
                    if index < rows.len() {
                        rows[index] = data;
                    }
                }
                self.sync_list_model_count(model);
                self.emit_list_model_data_changed(model, index as i64, "");
                Some(Ok(QmlValue::Undefined))
            }
            "setProperty" => {
                let index = args
                    .first()
                    .and_then(QmlValue::as_f64)
                    .map(|value| value.trunc().max(0.0) as usize)
                    .unwrap_or(usize::MAX);
                let Some(role) = args.get(1).map(QmlValue::to_js_string) else {
                    return Some(Err(JsError::new("ListModel.setProperty expects a role")));
                };
                let value = args.get(2).cloned().unwrap_or(QmlValue::Undefined);
                {
                    let rows = self.model_rows.entry(model).or_default();
                    if let Some(row) = rows.get_mut(index) {
                        row.insert(role.clone(), value);
                    }
                }
                self.sync_list_model_count(model);
                self.emit_list_model_data_changed(model, index as i64, &role);
                Some(Ok(QmlValue::Undefined))
            }
            "clear" => {
                if let Some(rows) = self.model_rows.get_mut(&model) {
                    rows.clear();
                }
                self.sync_list_model_count(model);
                self.emit_list_model_data_changed(model, -1, "");
                Some(Ok(QmlValue::Undefined))
            }
            _ => None,
        }
    }

    fn sync_object_model_change(
        &mut self,
        model: ObjectId,
        old_value: &QmlValue,
        new_value: &QmlValue,
    ) {
        let objects = |value: &QmlValue| -> Vec<ObjectId> {
            match value {
                QmlValue::Array(values) => values
                    .iter()
                    .filter_map(|value| value.as_object())
                    .collect(),
                QmlValue::Object(id) => vec![*id],
                _ => Vec::new(),
            }
        };
        let old = objects(old_value);
        let next = objects(new_value);
        let mut current = old;
        let mut events: Vec<(&'static str, ObjectId, usize)> = Vec::new();
        let mut index = 0usize;
        while index < current.len() {
            if next.contains(&current[index]) {
                index += 1;
            } else {
                let removed = current.remove(index);
                events.push(("objectRemovedPre", removed, index));
                events.push(("objectRemovedPost", removed, index));
            }
        }
        for (target_index, object) in next.iter().enumerate() {
            if target_index >= current.len() || current[target_index] != *object {
                if let Some(relative) = current
                    .iter()
                    .skip(target_index)
                    .position(|candidate| candidate == object)
                {
                    let old_index = target_index + relative;
                    let removed = current.remove(old_index);
                    events.push(("objectRemovedPre", removed, old_index));
                    events.push(("objectRemovedPost", removed, old_index));
                }
                current.insert(target_index, *object);
                events.push(("objectInsertedPre", *object, target_index));
                events.push(("objectInsertedPost", *object, target_index));
            }
        }
        for (signal, object, index) in events {
            self.pending_signals.push_back(PendingSignal {
                object: model,
                signal: signal.to_string(),
                args: vec![QmlValue::Object(object), QmlValue::Number(index as f64)],
            });
        }
    }

    fn view_index_extent(&self, item: ObjectId, horizontal: bool) -> f64 {
        let name = if horizontal { "width" } else { "height" };
        let number = |name: &str| {
            self.objects
                .get(&item)
                .and_then(|obj| obj.property(name))
                .and_then(|property| property.value.as_f64())
        };
        number(name)
            .or_else(|| {
                number(if horizontal {
                    "implicitWidth"
                } else {
                    "implicitHeight"
                })
            })
            .unwrap_or(0.0)
            .max(0.0)
    }

    fn view_item_position(&self, view: ObjectId, index: usize) -> (f64, f64, f64, f64) {
        let obj = match self.objects.get(&view) {
            Some(obj) => obj,
            None => return (0.0, 0.0, 0.0, 0.0),
        };
        let items = self
            .container_instances
            .get(&view)
            .cloned()
            .unwrap_or_default();
        if obj.builtin == BuiltinKind::GridView {
            let spacing = obj
                .property("spacing")
                .and_then(|p| p.value.as_f64())
                .unwrap_or(0.0)
                .max(0.0);
            let cell_width = obj
                .property("cellWidth")
                .and_then(|p| p.value.as_f64())
                .unwrap_or(100.0)
                .max(0.0);
            let cell_height = obj
                .property("cellHeight")
                .and_then(|p| p.value.as_f64())
                .unwrap_or(100.0)
                .max(0.0);
            let width = obj
                .property("width")
                .and_then(|p| p.value.as_f64())
                .unwrap_or(0.0);
            let height = obj
                .property("height")
                .and_then(|p| p.value.as_f64())
                .unwrap_or(0.0);
            let flow = obj
                .property("flow")
                .and_then(|p| p.value.as_f64())
                .map(|value| value.round() as i64)
                .unwrap_or(0);
            let count = items.len().max(1);
            let columns = if width > 0.0 && cell_width + spacing > 0.0 {
                (((width + spacing) / (cell_width + spacing)).floor() as usize).max(1)
            } else {
                1
            };
            let rows = if flow == 1 && height > 0.0 && cell_height + spacing > 0.0 {
                (((height + spacing) / (cell_height + spacing)).floor() as usize).max(1)
            } else {
                0
            };
            let (row, col) = if flow == 1 && rows > 0 {
                (index % rows, index / rows)
            } else {
                (index / columns, index % columns)
            };
            let x = col as f64 * (cell_width + spacing);
            let y = row as f64 * (cell_height + spacing);
            let total_cols = if flow == 1 && rows > 0 {
                count.div_ceil(rows).max(1)
            } else {
                columns
            };
            let total_rows = if flow == 1 && rows > 0 {
                rows
            } else {
                count.div_ceil(columns).max(1)
            };
            let content_width =
                total_cols as f64 * cell_width + total_cols.saturating_sub(1) as f64 * spacing;
            let content_height =
                total_rows as f64 * cell_height + total_rows.saturating_sub(1) as f64 * spacing;
            return (x, y, content_width, content_height);
        }
        let horizontal = obj
            .property("orientation")
            .and_then(|p| p.value.as_f64())
            .map(|value| value.round() as i64 == 1)
            .unwrap_or(false);
        let spacing = obj
            .property("spacing")
            .and_then(|p| p.value.as_f64())
            .unwrap_or(0.0)
            .max(0.0);
        let mut cursor = 0.0;
        let mut target_start = 0.0;
        let mut max_cross: f64 = 0.0;
        let mut total: f64 = 0.0;
        for (i, item) in items.iter().enumerate() {
            let extent = self.view_index_extent(*item, horizontal);
            let cross = self.view_index_extent(*item, !horizontal);
            if i == index {
                target_start = cursor;
            }
            cursor += extent + spacing;
            max_cross = max_cross.max(cross);
            total = cursor - spacing;
        }
        if items.is_empty() {
            total = 0.0;
        }
        let pos = target_start;
        if horizontal {
            (pos, 0.0, total, max_cross)
        } else {
            (0.0, pos, max_cross, total)
        }
    }

    fn position_view_at_index(&mut self, view: ObjectId, index: i64, mode: i64) {
        if index < 0 {
            return;
        }
        let Some(obj) = self.objects.get(&view) else {
            return;
        };
        let is_grid = obj.builtin == BuiltinKind::GridView;
        let horizontal = !is_grid
            && obj
                .property("orientation")
                .and_then(|p| p.value.as_f64())
                .map(|value| value.round() as i64 == 1)
                .unwrap_or(false);
        let width = obj
            .property("width")
            .and_then(|p| p.value.as_f64())
            .unwrap_or(0.0)
            .max(0.0);
        let height = obj
            .property("height")
            .and_then(|p| p.value.as_f64())
            .unwrap_or(0.0)
            .max(0.0);
        let (item_x, item_y, content_width, content_height) =
            self.view_item_position(view, index as usize);
        let item_extent = if horizontal || is_grid {
            self.container_instances
                .get(&view)
                .and_then(|items| items.get(index as usize).copied())
                .map(|item| {
                    if horizontal {
                        self.view_index_extent(item, true)
                    } else {
                        self.view_index_extent(item, false)
                    }
                })
                .unwrap_or(0.0)
        } else {
            self.container_instances
                .get(&view)
                .and_then(|items| items.get(index as usize).copied())
                .map(|item| self.view_index_extent(item, false))
                .unwrap_or(0.0)
        };
        let (old_x, old_y) = (
            self.get_property(view, "contentX")
                .ok()
                .and_then(|value| value.as_f64())
                .unwrap_or(0.0),
            self.get_property(view, "contentY")
                .ok()
                .and_then(|value| value.as_f64())
                .unwrap_or(0.0),
        );
        if is_grid {
            let start = item_y;
            let end = item_y + item_extent;
            let viewport = height;
            let target = match mode {
                0 => start,
                1 => start + item_extent * 0.5 - viewport * 0.5,
                2 => end - viewport,
                3 | 4 | 5 => {
                    if start < old_y {
                        start
                    } else if end > old_y + viewport {
                        end - viewport
                    } else {
                        old_y
                    }
                }
                _ => start,
            };
            let max_y = (content_height - height).max(0.0);
            let target = target.clamp(0.0, max_y);
            self.set_container_property(view, "contentY", QmlValue::Number(target));
        } else if horizontal {
            let start = item_x;
            let end = item_x + item_extent;
            let viewport = width;
            let target = match mode {
                0 => start,
                1 => start + item_extent * 0.5 - viewport * 0.5,
                2 => end - viewport,
                3 | 4 | 5 => {
                    if start < old_x {
                        start
                    } else if end > old_x + viewport {
                        end - viewport
                    } else {
                        old_x
                    }
                }
                _ => start,
            };
            let max_x = (content_width - width).max(0.0);
            let target = target.clamp(0.0, max_x);
            self.set_container_property(view, "contentX", QmlValue::Number(target));
        } else {
            let start = item_y;
            let end = item_y + item_extent;
            let viewport = height;
            let target = match mode {
                0 => start,
                1 => start + item_extent * 0.5 - viewport * 0.5,
                2 => end - viewport,
                3 | 4 | 5 => {
                    if start < old_y {
                        start
                    } else if end > old_y + viewport {
                        end - viewport
                    } else {
                        old_y
                    }
                }
                _ => start,
            };
            let max_y = (content_height - height).max(0.0);
            let target = target.clamp(0.0, max_y);
            self.set_container_property(view, "contentY", QmlValue::Number(target));
        }
    }

    fn view_step_current(&mut self, view: ObjectId, delta: i64) {
        let count = self.container_instances.get(&view).map_or(0, Vec::len) as i64;
        if count <= 0 {
            return;
        }
        let current = self
            .get_property(view, "currentIndex")
            .ok()
            .and_then(|value| value.as_f64())
            .map(|value| value as i64)
            .unwrap_or(-1);
        let wraps = self
            .get_property(view, "keyNavigationWraps")
            .ok()
            .is_some_and(|value| value.is_truthy());
        let mut next = if current < 0 {
            if delta >= 0 { 0 } else { count - 1 }
        } else {
            current + delta
        };
        if wraps {
            next = ((next % count) + count) % count;
        } else {
            next = next.clamp(0, count - 1);
        }
        self.set_container_property(view, "currentIndex", QmlValue::Number(next as f64));
        self.sync_view_selection(view);
    }

    fn list_view_method(
        &mut self,
        view: ObjectId,
        name: &str,
        args: &[QmlValue],
    ) -> Option<Result<QmlValue, JsError>> {
        match name {
            "itemAtIndex" => {
                let index = args
                    .first()
                    .and_then(QmlValue::as_f64)
                    .map(|value| value.trunc() as i64)
                    .unwrap_or(-1);
                Some(Ok(self.container_item_at(view, index)))
            }
            "positionViewAtIndex" => {
                let index = args
                    .first()
                    .and_then(QmlValue::as_f64)
                    .map(|value| value.trunc() as i64)
                    .unwrap_or(-1);
                let mode = args
                    .get(1)
                    .and_then(QmlValue::as_f64)
                    .map(|value| value.trunc() as i64)
                    .unwrap_or(0);
                self.position_view_at_index(view, index, mode);
                Some(Ok(QmlValue::Undefined))
            }
            "incrementCurrentIndex" => {
                self.view_step_current(view, 1);
                Some(Ok(QmlValue::Undefined))
            }
            "decrementCurrentIndex" => {
                self.view_step_current(view, -1);
                Some(Ok(QmlValue::Undefined))
            }
            "positionViewAtBeginning" => {
                self.set_container_property(view, "contentX", QmlValue::Number(0.0));
                self.set_container_property(view, "contentY", QmlValue::Number(0.0));
                Some(Ok(QmlValue::Undefined))
            }
            "positionViewAtEnd" => {
                let width = self
                    .get_property(view, "width")
                    .ok()
                    .and_then(|value| value.as_f64())
                    .unwrap_or(0.0);
                let height = self
                    .get_property(view, "height")
                    .ok()
                    .and_then(|value| value.as_f64())
                    .unwrap_or(0.0);
                let content_width = self
                    .get_property(view, "contentWidth")
                    .ok()
                    .and_then(|value| value.as_f64())
                    .unwrap_or(0.0);
                let content_height = self
                    .get_property(view, "contentHeight")
                    .ok()
                    .and_then(|value| value.as_f64())
                    .unwrap_or(0.0);
                self.set_container_property(
                    view,
                    "contentX",
                    QmlValue::Number((content_width - width).max(0.0)),
                );
                self.set_container_property(
                    view,
                    "contentY",
                    QmlValue::Number((content_height - height).max(0.0)),
                );
                Some(Ok(QmlValue::Undefined))
            }
            _ => None,
        }
    }
}

fn easing_curve_from_name(name: &str) -> i32 {
    match name {
        "Linear" => 0,
        "InQuad" => 1,
        "OutQuad" => 2,
        "InOutQuad" => 3,
        "InCubic" => 4,
        "OutCubic" => 5,
        "InOutCubic" => 6,
        "InQuart" => 7,
        "OutQuart" => 8,
        "InOutQuart" => 9,
        "InQuint" => 10,
        "OutQuint" => 11,
        "InOutQuint" => 12,
        "InSine" => 13,
        "OutSine" => 14,
        "InOutSine" => 15,
        "InExpo" => 16,
        "OutExpo" => 17,
        "InOutExpo" => 18,
        "InElastic" => 19,
        "OutElastic" => 20,
        "InOutElastic" => 21,
        "InBack" => 22,
        "OutBack" => 23,
        "InOutBack" => 24,
        _ => 0,
    }
}

fn parse_color(text: &str) -> Option<(f64, f64, f64, f64)> {
    let value = text.trim().to_ascii_lowercase();
    if let Some(hex) = value.strip_prefix('#') {
        let parse_pair = |slice: &str| u8::from_str_radix(slice, 16).ok().map(f64::from);
        return match hex.len() {
            3 => {
                let r = parse_pair(&hex[0..1])? * 17.0;
                let g = parse_pair(&hex[1..2])? * 17.0;
                let b = parse_pair(&hex[2..3])? * 17.0;
                Some((r, g, b, 255.0))
            }
            4 => {
                let a = parse_pair(&hex[0..1])? * 17.0;
                let r = parse_pair(&hex[1..2])? * 17.0;
                let g = parse_pair(&hex[2..3])? * 17.0;
                let b = parse_pair(&hex[3..4])? * 17.0;
                Some((r, g, b, a))
            }
            6 => {
                let r = parse_pair(&hex[0..2])?;
                let g = parse_pair(&hex[2..4])?;
                let b = parse_pair(&hex[4..6])?;
                Some((r, g, b, 255.0))
            }
            8 => {
                let a = parse_pair(&hex[0..2])?;
                let r = parse_pair(&hex[2..4])?;
                let g = parse_pair(&hex[4..6])?;
                let b = parse_pair(&hex[6..8])?;
                Some((r, g, b, a))
            }
            _ => None,
        };
    }
    let rgb = match value.as_str() {
        "transparent" => (0.0, 0.0, 0.0, 0.0),
        "black" => (0.0, 0.0, 0.0, 255.0),
        "white" => (255.0, 255.0, 255.0, 255.0),
        "red" => (255.0, 0.0, 0.0, 255.0),
        "green" => (0.0, 128.0, 0.0, 255.0),
        "blue" => (0.0, 0.0, 255.0, 255.0),
        "yellow" => (255.0, 255.0, 0.0, 255.0),
        "cyan" => (0.0, 255.0, 255.0, 255.0),
        "magenta" => (255.0, 0.0, 255.0, 255.0),
        "gray" | "grey" => (128.0, 128.0, 128.0, 255.0),
        "orange" => (255.0, 165.0, 0.0, 255.0),
        "purple" => (128.0, 0.0, 128.0, 255.0),
        _ => return None,
    };
    Some(rgb)
}

fn format_color(r: f64, g: f64, b: f64, a: f64) -> String {
    let r = r.round().clamp(0.0, 255.0) as u8;
    let g = g.round().clamp(0.0, 255.0) as u8;
    let b = b.round().clamp(0.0, 255.0) as u8;
    let a = a.round().clamp(0.0, 255.0) as u8;
    if a == 255 {
        format!("#{r:02x}{g:02x}{b:02x}")
    } else {
        format!("#{a:02x}{r:02x}{g:02x}{b:02x}")
    }
}

fn reset_timeline_node_iteration(node: &mut TimelineNode) {
    node.elapsed = 0.0;
    node.finished = false;
    match &mut node.kind {
        TimelineKind::Property { .. } | TimelineKind::Pause => {}
        TimelineKind::Script { executed, .. } => {
            *executed = false;
        }
        TimelineKind::Sequential { children, active } => {
            *active = 0;
            for child in children.iter_mut() {
                reset_timeline_subtree(child);
            }
        }
        TimelineKind::Parallel { children } => {
            for child in children.iter_mut() {
                reset_timeline_subtree(child);
            }
        }
    }
}

fn reset_timeline_subtree(node: &mut TimelineNode) {
    node.elapsed = 0.0;
    node.completed_loops = 0;
    node.finished = false;
    match &mut node.kind {
        TimelineKind::Property { .. } | TimelineKind::Pause => {}
        TimelineKind::Script { executed, .. } => {
            *executed = false;
        }
        TimelineKind::Sequential { children, active } => {
            *active = 0;
            for child in children.iter_mut() {
                reset_timeline_subtree(child);
            }
        }
        TimelineKind::Parallel { children } => {
            for child in children.iter_mut() {
                reset_timeline_subtree(child);
            }
        }
    }
}

fn timeline_targets_object(node: &TimelineNode, object: ObjectId) -> bool {
    if node.object == object {
        return true;
    }
    match &node.kind {
        TimelineKind::Property { spec, run } => {
            spec.target == Some(object)
                || spec.animation == object
                || run.as_ref().is_some_and(|run| run.target == object)
        }
        TimelineKind::Pause => false,
        TimelineKind::Script { object: script, .. } => *script == object,
        TimelineKind::Sequential { children, .. } | TimelineKind::Parallel { children } => children
            .iter()
            .any(|child| timeline_targets_object(child, object)),
    }
}

fn adjust_rotation_target(from: &QmlValue, to: &QmlValue, direction: i32) -> QmlValue {
    if direction == 0 {
        return to.clone();
    }
    let (Some(from_value), Some(to_value)) = (from.as_f64(), to.as_f64()) else {
        return to.clone();
    };
    let delta = match direction {
        1 => {
            let mut delta = (to_value - from_value) % 360.0;
            if delta > 180.0 {
                delta -= 360.0;
            } else if delta < -180.0 {
                delta += 360.0;
            }
            delta
        }
        2 => {
            let mut delta = (to_value - from_value) % 360.0;
            if delta <= 0.0 {
                delta += 360.0;
            }
            delta
        }
        3 => {
            let mut delta = (to_value - from_value) % 360.0;
            if delta >= 0.0 {
                delta -= 360.0;
            }
            delta
        }
        _ => to_value - from_value,
    };
    QmlValue::Number(from_value + delta)
}

pub(crate) fn interpolate_values(from: &QmlValue, to: &QmlValue, progress: f64) -> QmlValue {
    match (from, to) {
        (QmlValue::Number(a), QmlValue::Number(b)) => QmlValue::Number(a + (b - a) * progress),
        (QmlValue::String(a), QmlValue::String(b)) => {
            if let (Some((ar, ag, ab, aa)), Some((br, bg, bb, ba))) =
                (parse_color(a), parse_color(b))
            {
                QmlValue::String(format_color(
                    ar + (br - ar) * progress,
                    ag + (bg - ag) * progress,
                    ab + (bb - ab) * progress,
                    aa + (ba - aa) * progress,
                ))
            } else if progress < 0.5 {
                from.clone()
            } else {
                to.clone()
            }
        }
        _ => {
            if progress >= 1.0 {
                to.clone()
            } else {
                from.clone()
            }
        }
    }
}

pub(crate) fn values_equal(left: &QmlValue, right: &QmlValue) -> bool {
    match (left, right) {
        (QmlValue::Number(a), QmlValue::Number(b)) => (a.is_nan() && b.is_nan()) || a == b,
        _ => left.strict_eq(right),
    }
}

// ---------------------------------------------------------------------------
// JsHost implementation
// ---------------------------------------------------------------------------

impl JsHost for Engine {
    fn read_property(&mut self, object: ObjectId, name: &str) -> Option<QmlValue> {
        crate::profile::inc(&crate::profile::READ_PROP_CALLS);
        let _rp_guard = crate::profile::Guard::start(&crate::profile::READ_PROP_NS);
        let pid = self
            .objects
            .get(&object)?
            .property_index(name)
            .map(|index| PropertyId { object, index });
        if let Some(pid) = pid {
            if self.aliases.contains_key(&pid) {
                if let Some(target) = self.ensure_alias_resolved(pid) {
                    match target {
                        AliasTarget::Property(target_pid) => {
                            if let Some(recorder) = self.dep_recorder.as_mut() {
                                recorder.push(target_pid);
                            }
                            return self.read_property_raw(target_pid);
                        }
                        AliasTarget::Object(id) => return Some(QmlValue::Object(id)),
                        AliasTarget::Synthetic { object, property } => {
                            return self.read_synthetic_property(object, property);
                        }
                    }
                }
            }
            if let Some(recorder) = self.dep_recorder.as_mut() {
                recorder.push(pid);
            }
            if let Some(value) = self.read_property_raw(pid) {
                return Some(value);
            }
            return self
                .objects
                .get(&object)
                .and_then(|obj| obj.properties.get(pid.index as usize))
                .map(|property| property.value.clone());
        }
        if let Some(value) = self
            .objects
            .get(&object)
            .and_then(|obj| obj.dynamic_properties.get(name))
            .cloned()
        {
            return Some(value);
        }
        if let Some(value) = self.dynamic_common_property(object, name) {
            return Some(value);
        }
        if matches!(
            name,
            "left"
                | "right"
                | "top"
                | "bottom"
                | "horizontalCenter"
                | "verticalCenter"
                | "baseline"
        ) {
            if let Some(obj) = self.objects.get(&object) {
                if obj.property_index("width").is_some() && obj.property_index("height").is_some() {
                    return Some(QmlValue::String(format!("\u{1}anchor:{}:{name}", object.0)));
                }
            }
        }
        if name == "anchors" || name == "easing" {
            let group = self.ensure_group(object, name);
            return Some(QmlValue::Object(group));
        }
        if let Some(function) = self
            .objects
            .get(&object)
            .and_then(|obj| obj.functions.get(name))
        {
            return Some(QmlValue::Function(FunctionRef::Qml {
                owner: object,
                name: function.name.clone(),
            }));
        }
        let is_signal = self.objects.get(&object).is_some_and(|obj| {
            obj.signals.contains_key(name)
                || name.strip_suffix("Changed").is_some_and(|prop| {
                    obj.property_index(prop).is_some() || obj.dynamic_properties.contains_key(prop)
                })
        });
        if is_signal {
            return Some(QmlValue::Function(FunctionRef::Signal {
                owner: object,
                signal: name.to_string(),
            }));
        }
        if self
            .native_methods
            .contains_key(&(object, name.to_string()))
        {
            return Some(QmlValue::Function(FunctionRef::Builtin(format!(
                "native:{object}:{name}"
            ))));
        }
        None
    }

    fn write_property(
        &mut self,
        object: ObjectId,
        name: &str,
        value: QmlValue,
    ) -> Result<(), JsError> {
        self.assign_named_property(object, name, value, true, true)
            .map(|_| ())
    }

    fn lookup_identifier(&mut self, name: &str) -> Option<QmlValue> {
        crate::profile::inc(&crate::profile::LOOKUP_ID_CALLS);
        let _outer = crate::profile::Guard::start(&crate::profile::LOOKUP_ID_NS);
        let raw_current = *self.scope_stack.last()?;
        let current = self
            .group_owners
            .get(&raw_current)
            .copied()
            .unwrap_or(raw_current);
        if name == "parent" {
            return Some(
                self.objects
                    .get(&current)
                    .and_then(|obj| obj.parent)
                    .map(QmlValue::Object)
                    .unwrap_or(QmlValue::Null),
            );
        }
        if name == "this" {
            return Some(QmlValue::Object(current));
        }
        // Identifier-resolution cache (keyed by scope object): repeated
        // reads of the same name within one binding evaluation skip the
        // parent-chain walk. Only property/id resolutions are cached;
        // dynamic values are still read fresh on every hit.
        if self.ident_cache_scope != Some(raw_current) {
            self.ident_resolution_cache.clear();
            self.ident_cache_scope = Some(raw_current);
        }
        if let Some(cached) = self.ident_resolution_cache.get(name).copied() {
            return match cached {
                IdentResolution::Property(pid) => self.read_property(pid.object, name),
                IdentResolution::Object(object) => Some(QmlValue::Object(object)),
            };
        }
        let _attached_guard = crate::profile::Guard::start(&crate::profile::LOOKUP_ID_ATTACHED_NS);
        let _attached = self.attached_namespace_value(name, current);
        drop(_attached_guard);
        if let Some(value) = _attached {
            return Some(value);
        }
        let mut cursor = Some(current);
        while let Some(object) = cursor {
            crate::profile::inc(&crate::profile::LOOKUP_ID_PARENTS_VISITED);
            let Some(obj) = self.objects.get(&object) else {
                break;
            };
            if let Some(index) = obj.property_index(name) {
                let pid = PropertyId { object, index };
                self.ident_resolution_cache
                    .insert(name.to_string(), IdentResolution::Property(pid));
                return self.read_property(object, name);
            }
            if obj.dynamic_properties.contains_key(name) {
                return self.read_property(object, name);
            }
            let _dcg = crate::profile::Guard::start(&crate::profile::LOOKUP_ID_DYNAMIC_COMMON_NS);
            let _dc = self.dynamic_common_property(object, name);
            drop(_dcg);
            if let Some(value) = _dc {
                return Some(value);
            }
            if let Some(function) = obj.functions.get(name) {
                return Some(QmlValue::Function(FunctionRef::Qml {
                    owner: object,
                    name: function.name.clone(),
                }));
            }
            if object == current && name == "anchors" {
                let group = self.ensure_group(current, "anchors");
                return Some(QmlValue::Object(group));
            }
            cursor = obj.parent;
        }
        let override_scope = self
            .binding_scope_override
            .filter(|(owner, _)| self.scope_stack.last().copied() == Some(*owner))
            .map(|(_, scope)| scope);
        let scope = override_scope.or_else(|| self.objects.get(&current).map(|obj| obj.scope))?;
        let mut scope_cursor = Some(scope);
        while let Some(scope_id) = scope_cursor {
            crate::profile::inc(&crate::profile::LOOKUP_ID_SCOPE_CHAIN_VISITED);
            let Some(scope_data) = self.scopes.get(&scope_id) else {
                break;
            };
            if let Some(object) = scope_data.ids.get(name) {
                let object = *object;
                self.ident_resolution_cache
                    .insert(name.to_string(), IdentResolution::Object(object));
                return Some(QmlValue::Object(object));
            }
            scope_cursor = scope_data.parent;
        }
        let _imp_guard = crate::profile::Guard::start(&crate::profile::LOOKUP_ID_IMPORTS_NS);
        let _imp_result = if let Some(imports) = self.scope_imports.get(&scope).cloned() {
            if let Some(path) = self.resolve_component_in_imports(&imports, name) {
                if !self.loading_singletons.contains(&path) {
                    if let Ok(document) = self.parse_qml_file(&path) {
                        if document.is_singleton() {
                            match self.instantiate_file_component(&path, None) {
                                Ok(object) => {
                                    if let Some(scope_data) = self.scopes.get_mut(&scope) {
                                        scope_data.ids.insert(name.to_string(), object);
                                    }
                                    return Some(QmlValue::Object(object));
                                }
                                Err(error) => {
                                    self.diagnostics.push(Diagnostic::new(
                                        Severity::Error,
                                        format!("failed to load singleton '{name}': {error}"),
                                    ));
                                    return None;
                                }
                            }
                        }
                    }
                }
            }
            None
        } else {
            None
        };
        drop(_imp_guard);
        if let Some(value) = _imp_result {
            return if matches!(value, QmlValue::Object(_)) {
                Some(value)
            } else {
                Some(value)
            };
        }
        if let Some(value) = self.globals.get(name) {
            return Some(value.clone());
        }
        if self.native_functions.contains_key(name) {
            return Some(QmlValue::Function(FunctionRef::Builtin(name.to_string())));
        }
        let _ns_guard = crate::profile::Guard::start(&crate::profile::LOOKUP_ID_NAMESPACE_NS);
        let _ns = Engine::namespace_value(name);
        drop(_ns_guard);
        _ns
    }

    fn write_identifier(&mut self, name: &str, value: QmlValue) -> Result<(), JsError> {
        let raw_current = *self
            .scope_stack
            .last()
            .ok_or_else(|| JsError::new("no evaluation scope"))?;
        let current = self
            .group_owners
            .get(&raw_current)
            .copied()
            .unwrap_or(raw_current);
        let mut cursor = Some(current);
        while let Some(object) = cursor {
            let Some(obj) = self.objects.get(&object) else {
                break;
            };
            if let Some(index) = obj.property_index(name) {
                let pid = PropertyId { object, index };
                self.assign_property_id(pid, value, true, true)?;
                return Ok(());
            }
            if obj.dynamic_properties.contains_key(name) {
                if let Some(obj) = self.objects.get_mut(&object) {
                    let previous = obj.dynamic_properties.get(name).cloned();
                    obj.dynamic_properties
                        .insert(name.to_string(), value.clone());
                    self.index_video_slot_write(object, name, &value);
                    if previous.as_ref() != Some(&value) {
                        self.note_object_dirty(object);
                    }
                }
                return Ok(());
            }
            cursor = obj.parent;
        }
        // Check id scope for a clearer error.
        let override_scope = self
            .binding_scope_override
            .filter(|(owner, _)| self.scope_stack.last().copied() == Some(*owner))
            .map(|(_, scope)| scope);
        let scope = override_scope.or_else(|| self.objects.get(&current).map(|obj| obj.scope));
        if let Some(scope_id) = scope {
            let mut cursor = Some(scope_id);
            while let Some(id) = cursor {
                if let Some(scope) = self.scopes.get(&id) {
                    if scope.ids.contains_key(name) {
                        return Err(JsError::new(format!("cannot assign to id '{name}'")));
                    }
                    cursor = scope.parent;
                } else {
                    break;
                }
            }
        }
        if self.config.strict {
            return Err(JsError::new(format!("unknown identifier '{name}'")));
        }
        if let Some(obj) = self.objects.get_mut(&current) {
            let previous = obj.dynamic_properties.get(name).cloned();
            obj.dynamic_properties
                .insert(name.to_string(), value.clone());
            self.index_video_slot_write(current, name, &value);
            if previous.as_ref() != Some(&value) {
                self.note_object_dirty(current);
            }
            Ok(())
        } else {
            Err(JsError::new(format!("unknown identifier '{name}'")))
        }
    }

    fn current_scope_object(&mut self) -> Option<ObjectId> {
        self.scope_stack.last().copied()
    }

    fn push_scope(&mut self, object: ObjectId) {
        self.scope_stack.push(object);
    }

    fn pop_scope(&mut self) {
        self.scope_stack.pop();
    }

    fn function_info(&mut self, object: ObjectId, name: &str) -> Option<FunctionInfo> {
        let obj = self.objects.get(&object)?;
        let function = obj.functions.get(name)?;
        Some(FunctionInfo {
            owner: object,
            name: function.name.clone(),
            params: function.params.clone(),
            body: function.body.clone(),
        })
    }

    fn lookup_function(&mut self, name: &str) -> Option<FunctionInfo> {
        let raw_current = *self.scope_stack.last()?;
        let current = self
            .group_owners
            .get(&raw_current)
            .copied()
            .unwrap_or(raw_current);
        let mut cursor = Some(current);
        while let Some(object) = cursor {
            let obj = self.objects.get(&object)?;
            if obj.functions.contains_key(name) {
                return self.function_info(object, name);
            }
            cursor = obj.parent;
        }
        None
    }

    fn call_signal(&mut self, name: &str, args: &[QmlValue]) -> bool {
        let Some(raw_current) = self.scope_stack.last().copied() else {
            return false;
        };
        let current = self
            .group_owners
            .get(&raw_current)
            .copied()
            .unwrap_or(raw_current);
        let mut cursor = Some(current);
        while let Some(object) = cursor {
            let Some(obj) = self.objects.get(&object) else {
                break;
            };
            if obj.signals.contains_key(name) {
                self.pending_signals.push_back(PendingSignal {
                    object,
                    signal: name.to_string(),
                    args: args.to_vec(),
                });
                return true;
            }
            cursor = obj.parent;
        }
        false
    }

    fn has_method(&mut self, object: ObjectId, name: &str) -> bool {
        let Some(obj) = self.objects.get(&object) else {
            return false;
        };
        if obj.signals.contains_key(name) || obj.functions.contains_key(name) {
            return true;
        }
        if name == "destroy" {
            return true;
        }
        if self
            .native_methods
            .contains_key(&(object, name.to_string()))
        {
            return true;
        }
        if self.has_quick_method(object, name) {
            return true;
        }
        match obj.builtin {
            BuiltinKind::Timer => matches!(name, "start" | "stop" | "restart"),
            BuiltinKind::Component => matches!(name, "createObject" | "destroy"),
            BuiltinKind::Animation => matches!(name, "start" | "stop" | "restart"),
            BuiltinKind::Loader => matches!(name, "reload" | "setSource"),
            BuiltinKind::Repeater => name == "itemAt",
            BuiltinKind::Instantiator => name == "objectAt",
            BuiltinKind::ListModel => matches!(
                name,
                "append"
                    | "insert"
                    | "remove"
                    | "move"
                    | "get"
                    | "getProperty"
                    | "set"
                    | "setProperty"
                    | "clear"
            ),
            BuiltinKind::ObjectModel => matches!(name, "indexOf" | "rowCount"),
            BuiltinKind::ScriptModel => matches!(name, "rowCount"),
            BuiltinKind::ListView | BuiltinKind::GridView => matches!(
                name,
                "itemAtIndex"
                    | "positionViewAtIndex"
                    | "incrementCurrentIndex"
                    | "decrementCurrentIndex"
                    | "positionViewAtBeginning"
                    | "positionViewAtEnd"
            ),
            BuiltinKind::ListElement => false,
            BuiltinKind::AnimationGroup => matches!(name, "start" | "stop" | "restart"),
            BuiltinKind::Behavior | BuiltinKind::Anchors | BuiltinKind::Layout => false,
            BuiltinKind::Connections | BuiltinKind::Generic | BuiltinKind::Binding => {
                name == "destroy"
            }
        }
    }

    fn is_signal(&mut self, name: &str) -> bool {
        let Some(raw_current) = self.scope_stack.last().copied() else {
            return false;
        };
        let current = self
            .group_owners
            .get(&raw_current)
            .copied()
            .unwrap_or(raw_current);
        let mut cursor = Some(current);
        while let Some(object) = cursor {
            let Some(obj) = self.objects.get(&object) else {
                break;
            };
            if obj.signals.contains_key(name) {
                return true;
            }
            cursor = obj.parent;
        }
        false
    }

    fn call_method(
        &mut self,
        object: ObjectId,
        name: &str,
        args: &[QmlValue],
    ) -> Option<Result<QmlValue, JsError>> {
        let builtin = self.objects.get(&object)?.builtin;
        if name == "destroy" {
            if self.objects.contains_key(&object) {
                if self.js.is_none() {
                    self.pending_destroy.push_back(object);
                } else {
                    self.destroy_object(object);
                }
            }
            return Some(Ok(QmlValue::Undefined));
        }
        self.record_quick_method_dependencies(object, name, args);
        if let Some(handler) = self.native_methods.remove(&(object, name.to_string())) {
            let result = {
                let mut handler = handler.borrow_mut();
                handler(self, object, args)
            };
            if self.objects.contains_key(&object) {
                self.native_methods
                    .insert((object, name.to_string()), handler);
            }
            return Some(result);
        }
        if self.has_quick_method(object, name) {
            if let Some(result) = self.call_quick_method(object, name, args) {
                return Some(result);
            }
        }
        match builtin {
            BuiltinKind::Timer => match name {
                "start" => Some(self.timer_start(object).map(|_| QmlValue::Undefined)),
                "stop" => Some(
                    self.assign_named_property(
                        object,
                        "running",
                        QmlValue::Bool(false),
                        false,
                        false,
                    )
                    .map(|_| QmlValue::Undefined),
                ),
                "restart" => Some(
                    self.assign_named_property(
                        object,
                        "running",
                        QmlValue::Bool(false),
                        false,
                        false,
                    )
                    .and_then(|_| self.timer_start(object))
                    .map(|_| QmlValue::Undefined),
                ),
                _ => None,
            },
            BuiltinKind::Component => match name {
                "createObject" => {
                    let parent = args.first().and_then(QmlValue::as_object);
                    let properties = match args.get(1) {
                        Some(QmlValue::Map(map)) => Some(
                            map.iter()
                                .filter(|(key, _)| !key.starts_with("__"))
                                .map(|(key, value)| (key.clone(), value.clone()))
                                .collect(),
                        ),
                        _ => None,
                    };
                    Some(
                        self.create_object_from_component(object, parent, properties)
                            .map(QmlValue::Object)
                            .map_err(|error| JsError::new(error.to_string())),
                    )
                }
                _ => None,
            },
            BuiltinKind::Animation => match name {
                "start" => Some(
                    self.assign_named_property(
                        object,
                        "running",
                        QmlValue::Bool(true),
                        false,
                        false,
                    )
                    .map(|_| QmlValue::Undefined),
                ),
                "stop" => Some(
                    self.assign_named_property(
                        object,
                        "running",
                        QmlValue::Bool(false),
                        false,
                        false,
                    )
                    .map(|_| QmlValue::Undefined),
                ),
                "restart" => {
                    self.animations.remove(&object);
                    Some(
                        self.assign_named_property(
                            object,
                            "running",
                            QmlValue::Bool(true),
                            false,
                            false,
                        )
                        .map(|_| QmlValue::Undefined),
                    )
                }
                _ => None,
            },
            BuiltinKind::Loader => match name {
                "reload" => {
                    self.enqueue_container(object);
                    Some(Ok(QmlValue::Undefined))
                }
                "setSource" => {
                    let source = args.first().map(QmlValue::to_js_string).unwrap_or_default();
                    Some(
                        self.assign_named_property(
                            object,
                            "source",
                            QmlValue::String(source),
                            true,
                            false,
                        )
                        .map(|_| {
                            self.enqueue_container(object);
                            QmlValue::Undefined
                        }),
                    )
                }
                _ => None,
            },
            BuiltinKind::Repeater => match name {
                "itemAt" => {
                    let index = args
                        .first()
                        .and_then(QmlValue::as_f64)
                        .map(|value| value.trunc() as i64)
                        .unwrap_or(-1);
                    Some(Ok(self.container_item_at(object, index)))
                }
                _ => None,
            },
            BuiltinKind::Instantiator => match name {
                "objectAt" => {
                    let index = args
                        .first()
                        .and_then(QmlValue::as_f64)
                        .map(|value| value.trunc() as i64)
                        .unwrap_or(-1);
                    Some(Ok(self.container_item_at(object, index)))
                }
                _ => None,
            },
            BuiltinKind::ListModel => self.list_model_method(object, name, args),
            BuiltinKind::ObjectModel => match name {
                "indexOf" => {
                    let target = args.first().and_then(QmlValue::as_object);
                    let values = self
                        .get_property(object, "values")
                        .ok()
                        .and_then(|value| match value {
                            QmlValue::Array(items) => Some(items),
                            _ => None,
                        })
                        .unwrap_or_default();
                    let index = target
                        .and_then(|target| {
                            values
                                .iter()
                                .position(|value| value.as_object() == Some(target))
                        })
                        .map(|index| index as f64)
                        .unwrap_or(-1.0);
                    Some(Ok(QmlValue::Number(index)))
                }
                "rowCount" => {
                    let count = match self.get_property(object, "values").ok() {
                        Some(QmlValue::Array(items)) => items.len() as f64,
                        _ => 0.0,
                    };
                    Some(Ok(QmlValue::Number(count)))
                }
                _ => None,
            },
            BuiltinKind::ScriptModel => match name {
                "rowCount" => {
                    let count = match self.get_property(object, "values").ok() {
                        Some(QmlValue::Array(items)) => items.len() as f64,
                        _ => 0.0,
                    };
                    Some(Ok(QmlValue::Number(count)))
                }
                _ => None,
            },
            BuiltinKind::ListView | BuiltinKind::GridView => {
                self.list_view_method(object, name, args)
            }
            BuiltinKind::ListElement => None,
            BuiltinKind::AnimationGroup => match name {
                "start" => Some(
                    self.assign_named_property(
                        object,
                        "running",
                        QmlValue::Bool(true),
                        false,
                        false,
                    )
                    .map(|_| QmlValue::Undefined),
                ),
                "stop" => Some(
                    self.assign_named_property(
                        object,
                        "running",
                        QmlValue::Bool(false),
                        false,
                        false,
                    )
                    .map(|_| QmlValue::Undefined),
                ),
                "restart" => {
                    self.animation_groups.remove(&object);
                    self.enqueue_container(object);
                    Some(
                        self.assign_named_property(
                            object,
                            "running",
                            QmlValue::Bool(true),
                            false,
                            false,
                        )
                        .map(|_| QmlValue::Undefined),
                    )
                }
                _ => None,
            },
            BuiltinKind::Behavior | BuiltinKind::Anchors | BuiltinKind::Layout => None,
            BuiltinKind::Connections | BuiltinKind::Generic | BuiltinKind::Binding => {
                if self
                    .objects
                    .get(&object)
                    .is_some_and(|obj| obj.signals.contains_key(name))
                {
                    if let Err(error) = self.emit_signal_now(object, name, args.to_vec()) {
                        return Some(Err(JsError::new(error.to_string())));
                    }
                    return Some(Ok(QmlValue::Undefined));
                }
                if name == "destroy" {
                    if self.objects.contains_key(&object) {
                        self.destroy_object(object);
                    }
                    return Some(Ok(QmlValue::Undefined));
                }
                None
            }
        }
    }

    fn update_map_property(
        &mut self,
        identifier: &str,
        key: &str,
        value: QmlValue,
    ) -> Result<bool, JsError> {
        let Some(raw_current) = self.scope_stack.last().copied() else {
            return Ok(false);
        };
        let current = self
            .group_owners
            .get(&raw_current)
            .copied()
            .unwrap_or(raw_current);
        let mut cursor = Some(current);
        while let Some(object) = cursor {
            let Some(obj) = self.objects.get_mut(&object) else {
                break;
            };
            if let Some(index) = obj.property_index(identifier) {
                let idx = index as usize;
                if let Some(property) = obj.properties.get_mut(idx) {
                    if let QmlValue::Map(map) = &mut property.value {
                        map.insert(key.to_string(), value);
                        return Ok(true);
                    }
                }
            }
            if let Some(existing) = obj.dynamic_properties.get_mut(identifier) {
                if let QmlValue::Map(map) = existing {
                    map.insert(key.to_string(), value);
                    return Ok(true);
                }
            }
            cursor = obj.parent;
        }
        Ok(false)
    }

    fn update_object_map_property(
        &mut self,
        object: ObjectId,
        property: &str,
        key: &str,
        value: QmlValue,
    ) -> Result<bool, JsError> {
        let Some(obj) = self.objects.get_mut(&object) else {
            return Ok(false);
        };
        if let Some(index) = obj.property_index(property) {
            if let Some(slot) = obj.properties.get_mut(index as usize) {
                if let QmlValue::Map(map) = &mut slot.value {
                    map.insert(key.to_string(), value);
                    return Ok(true);
                }
            }
            return Ok(false);
        }
        if let Some(existing) = obj.dynamic_properties.get_mut(property) {
            if let QmlValue::Map(map) = existing {
                map.insert(key.to_string(), value);
                return Ok(true);
            }
        }
        Ok(false)
    }

    fn read_object_map_entry(
        &mut self,
        object: ObjectId,
        property: &str,
        key: &str,
    ) -> Result<Option<QmlValue>, JsError> {
        let Some(obj) = self.objects.get(&object) else {
            return Ok(None);
        };
        let value = if let Some(index) = obj.property_index(property) {
            obj.properties.get(index as usize).map(|slot| &slot.value)
        } else {
            obj.dynamic_properties.get(property)
        };
        match value {
            Some(QmlValue::Map(map)) => {
                Ok(Some(map.get(key).cloned().unwrap_or(QmlValue::Undefined)))
            }
            _ => Ok(None),
        }
    }

    fn call_scope_method(
        &mut self,
        name: &str,
        args: &[QmlValue],
    ) -> Option<Result<QmlValue, JsError>> {
        let raw_current = self.scope_stack.last().copied()?;
        let current = self
            .group_owners
            .get(&raw_current)
            .copied()
            .unwrap_or(raw_current);
        if !self.objects.contains_key(&current) {
            return None;
        }
        if self.has_method(current, name) {
            self.call_method(current, name, args)
        } else {
            None
        }
    }

    fn call_global_function(
        &mut self,
        name: &str,
        args: &[QmlValue],
    ) -> Option<Result<QmlValue, JsError>> {
        let handler = self.native_functions.remove(name)?;
        let result = {
            let mut handler = handler.borrow_mut();
            handler(self, args)
        };
        self.native_functions.insert(name.to_string(), handler);
        Some(result)
    }

    fn connect_signal(
        &mut self,
        object: ObjectId,
        signal: &str,
        callback: QmlValue,
    ) -> Result<(), JsError> {
        if !self.objects.contains_key(&object) {
            return Err(JsError::new(format!("cannot connect signal on {object}")));
        }
        if !matches!(callback, QmlValue::Function(_)) {
            return Err(JsError::new("signal callback is not a function"));
        }
        if self.signal_connections.iter().any(|connection| {
            connection.object == object
                && connection.signal == signal
                && connection.callback == callback
        }) {
            return Ok(());
        }
        let scope = self
            .scope_stack
            .last()
            .copied()
            .filter(|id| self.objects.contains_key(id))
            .unwrap_or(object);
        self.signal_connection_index.clear();
        self.signal_connections.push(SignalConnection {
            object,
            signal: signal.to_string(),
            callback,
            scope,
        });
        Ok(())
    }

    fn disconnect_signal(
        &mut self,
        object: ObjectId,
        signal: &str,
        callback: QmlValue,
    ) -> Result<(), JsError> {
        let remove_all = matches!(callback, QmlValue::Undefined | QmlValue::Null);
        self.signal_connection_index.clear();
        self.signal_connections.retain(|connection| {
            if connection.object != object || connection.signal != signal {
                return true;
            }
            if remove_all {
                return false;
            }
            connection.callback != callback
        });
        Ok(())
    }

    fn emit_object_signal(
        &mut self,
        object: ObjectId,
        signal: &str,
        args: &[QmlValue],
    ) -> Result<(), JsError> {
        self.emit_signal(object, signal, args.to_vec())
            .map_err(|error| JsError::new(error.to_string()))
    }

    fn now_ms(&mut self) -> f64 {
        self.clock_ms
    }
}

impl Engine {
    fn timer_start(&mut self, object: ObjectId) -> Result<(), JsError> {
        self.timer_elapsed.insert(object, 0.0);
        let was_running = self.read_bool_property(object, "running");
        if was_running {
            self.timer_on_start_fired.remove(&object);
        }
        self.assign_named_property(object, "running", QmlValue::Bool(true), false, false)?;
        if was_running {
            // start() while running restarts the countdown; triggeredOnStart
            // still applies if requested.
            let triggered_on_start = self.read_bool_property(object, "triggeredOnStart");
            if triggered_on_start && self.timer_on_start_fired.insert(object) {
                self.pending_signals.push_back(PendingSignal {
                    object,
                    signal: "triggered".to_string(),
                    args: Vec::new(),
                });
            }
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// QtQuick core additions: focus, keyboard, Keys, TextInput, geometry, grabbing
// ---------------------------------------------------------------------------

/// Headless keyboard event used by [`Engine::dispatch_key_event`].
#[derive(Debug, Clone, PartialEq)]
pub struct KeyEvent {
    /// Qt-style key code (for example `16777220` for Return or an ASCII code).
    pub key: u32,
    pub text: String,
    pub modifiers: u32,
    pub is_auto_repeat: bool,
    pub accepted: bool,
}

impl Default for KeyEvent {
    fn default() -> Self {
        Self {
            key: 0,
            text: String::new(),
            modifiers: 0,
            is_auto_repeat: false,
            accepted: false,
        }
    }
}

impl KeyEvent {
    pub fn new(key: u32, modifiers: u32) -> Self {
        Self {
            key,
            modifiers,
            ..Self::default()
        }
    }

    pub fn with_text(mut self, text: impl Into<String>) -> Self {
        self.text = text.into();
        self
    }
}

/// Common Qt key codes (matching `Qt.Key_*`).
pub const KEY_ESCAPE: u32 = 0x0100_0000;
pub const KEY_TAB: u32 = 0x0100_0001;
pub const KEY_BACKTAB: u32 = 0x0100_0002;
pub const KEY_BACKSPACE: u32 = 0x0100_0003;
pub const KEY_RETURN: u32 = 0x0100_0004;
pub const KEY_ENTER: u32 = 0x0100_0005;
pub const KEY_DELETE: u32 = 0x0100_0007;
pub const KEY_HOME: u32 = 0x0100_0010;
pub const KEY_END: u32 = 0x0100_0011;
pub const KEY_LEFT: u32 = 0x0100_0012;
pub const KEY_UP: u32 = 0x0100_0013;
pub const KEY_RIGHT: u32 = 0x0100_0014;
pub const KEY_DOWN: u32 = 0x0100_0015;
pub const KEY_SPACE: u32 = 32;

fn key_mods(modifiers: u32) -> (bool, bool, bool, bool) {
    let high = modifiers & 0x1e00_0000 != 0;
    if high {
        (
            modifiers & 0x0200_0000 != 0,
            modifiers & 0x0400_0000 != 0,
            modifiers & 0x0800_0000 != 0,
            modifiers & 0x1000_0000 != 0,
        )
    } else {
        (
            modifiers & 1 != 0,
            modifiers & 2 != 0,
            modifiers & 4 != 0,
            modifiers & 8 != 0,
        )
    }
}

fn input_mask_is_placeholder(ch: char) -> bool {
    matches!(
        ch,
        '9' | '0' | 'A' | 'a' | 'N' | 'n' | 'X' | 'x' | 'D' | 'd' | '#' | 'H' | 'h' | 'B' | 'b'
    )
}

fn input_mask_char_matches(mask: char, ch: char) -> bool {
    match mask {
        '9' | '0' | 'D' | 'd' => ch.is_ascii_digit(),
        'A' | 'a' => ch.is_ascii_alphabetic(),
        'N' | 'n' => ch.is_ascii_alphanumeric(),
        'X' | 'x' => !ch.is_control(),
        '#' => ch.is_ascii_digit() || ch == '-' || ch == '+',
        'H' | 'h' => ch.is_ascii_hexdigit(),
        'B' | 'b' => ch == '0' || ch == '1',
        _ => ch == mask,
    }
}

fn input_mask_prefix_ok(text: &str, mask: &str) -> bool {
    if mask.is_empty() {
        return true;
    }
    let mask_chars: Vec<char> = mask.chars().collect();
    let text_chars: Vec<char> = text.chars().collect();
    if text_chars.len() > mask_chars.len() {
        return false;
    }
    for (index, ch) in text_chars.iter().enumerate() {
        let mask_ch = mask_chars[index];
        if input_mask_is_placeholder(mask_ch) {
            if !input_mask_char_matches(mask_ch, *ch) {
                return false;
            }
        } else if mask_ch == ';' {
            break;
        } else if mask_ch != *ch {
            return false;
        }
    }
    true
}

fn input_mask_complete(text: &str, mask: &str) -> bool {
    if mask.is_empty() {
        return true;
    }
    let mask_chars: Vec<char> = mask.chars().take_while(|ch| *ch != ';').collect();
    let text_chars: Vec<char> = text.chars().collect();
    if text_chars.len() != mask_chars.len() {
        return false;
    }
    for (ch, mask_ch) in text_chars.iter().zip(mask_chars.iter()) {
        if input_mask_is_placeholder(*mask_ch) {
            if !input_mask_char_matches(*mask_ch, *ch) {
                return false;
            }
        } else if mask_ch != ch {
            return false;
        }
    }
    true
}

impl Engine {
    fn obj_type(&self, object: ObjectId) -> &str {
        self.objects
            .get(&object)
            .map(|obj| obj.type_name.as_str())
            .unwrap_or("")
    }

    fn record_quick_dependency(&mut self, object: ObjectId, name: &str) {
        if let Some(pid) = self.property_id(object, name) {
            if let Some(recorder) = self.dep_recorder.as_mut() {
                recorder.push(pid);
            }
        }
    }

    fn record_transform_dependencies(&mut self, item: ObjectId) {
        let mut cursor = Some(item);
        let mut guard = 0;
        while let Some(id) = cursor {
            guard += 1;
            if guard > 256 {
                break;
            }
            let parent = self.objects.get(&id).and_then(|obj| obj.parent);
            for name in ["x", "y", "scale"] {
                self.record_quick_dependency(id, name);
            }
            cursor = parent;
        }
    }

    fn record_quick_method_dependencies(
        &mut self,
        object: ObjectId,
        name: &str,
        args: &[QmlValue],
    ) {
        match name {
            "contains" => {
                self.record_quick_dependency(object, "width");
                self.record_quick_dependency(object, "height");
            }
            "mapToItem" | "mapFromItem" => {
                self.record_transform_dependencies(object);
                if let Some(target) = args.first().and_then(QmlValue::as_object) {
                    self.record_transform_dependencies(target);
                }
            }
            "childAt" => {
                let children = self
                    .objects
                    .get(&object)
                    .map(|obj| obj.children.clone())
                    .unwrap_or_default();
                for child in children {
                    for prop in ["x", "y", "width", "height", "scale", "visible", "z"] {
                        self.record_quick_dependency(child, prop);
                    }
                }
            }
            "grabToImage" => {
                self.record_quick_dependency(object, "width");
                self.record_quick_dependency(object, "height");
            }
            "positionToRectangle" => {
                self.record_quick_dependency(object, "cursorPosition");
                if let Some(group) = self
                    .group_objects
                    .get(&(object, "font".to_string()))
                    .copied()
                {
                    self.record_quick_dependency(group, "pixelSize");
                }
            }
            _ => {}
        }
    }

    fn quick_number(&self, object: ObjectId, name: &str, fallback: f64) -> f64 {
        self.get_property(object, name)
            .ok()
            .and_then(|value| value.as_f64())
            .unwrap_or(fallback)
    }

    fn quick_int(&self, object: ObjectId, name: &str, fallback: i64) -> i64 {
        self.quick_number(object, name, fallback as f64).round() as i64
    }

    fn quick_bool(&self, object: ObjectId, name: &str, fallback: bool) -> bool {
        self.get_property(object, name)
            .map(|value| value.is_truthy())
            .unwrap_or(fallback)
    }

    fn quick_string(&self, object: ObjectId, name: &str) -> String {
        self.get_property(object, name)
            .map(|value| value.to_js_string())
            .unwrap_or_default()
    }

    pub(crate) fn call_native_global(
        &mut self,
        name: &str,
        args: &[QmlValue],
    ) -> Option<Result<QmlValue, JsError>> {
        let handler = self.native_functions.remove(name)?;
        let result = {
            let mut handler = handler.borrow_mut();
            handler(self, args)
        };
        self.native_functions.insert(name.to_string(), handler);
        Some(result)
    }

    pub fn clipboard_text(&self) -> String {
        self.clipboard_text.clone()
    }

    pub fn set_clipboard_text(&mut self, text: impl Into<String>) {
        let text = text.into();
        self.clipboard_text = text.clone();
        let _ = self.call_native_global("__kani_clipboard_set", &[QmlValue::String(text)]);
    }

    fn clipboard_get(&mut self) -> String {
        if let Some(Ok(QmlValue::String(text))) =
            self.call_native_global("__kani_clipboard_get", &[])
        {
            self.clipboard_text = text.clone();
            return text;
        }
        self.clipboard_text.clone()
    }

    fn clipboard_set(&mut self, text: String) {
        self.clipboard_text = text.clone();
        let _ = self.call_native_global("__kani_clipboard_set", &[QmlValue::String(text)]);
    }

    // ------------------------------------------------------------------
    // Focus management
    // ------------------------------------------------------------------

    fn is_focus_scope(&self, object: ObjectId) -> bool {
        let Some(obj) = self.objects.get(&object) else {
            return false;
        };
        obj.type_name == "FocusScope"
            || obj
                .property("focusScope")
                .map(|prop| prop.value.is_truthy())
                .unwrap_or(false)
            || obj
                .dynamic_properties
                .get("focusScope")
                .map(QmlValue::is_truthy)
                .unwrap_or(false)
    }

    fn find_focus_child(&self, scope: ObjectId) -> Option<ObjectId> {
        fn descendant_with_focus(
            engine: &Engine,
            object: ObjectId,
            depth: usize,
        ) -> Option<ObjectId> {
            if depth > 128 {
                return None;
            }
            let obj = engine.objects.get(&object)?;
            for child in &obj.children {
                let Some(child_obj) = engine.objects.get(child) else {
                    continue;
                };
                if child_obj.destroyed
                    || matches!(
                        child_obj.type_name.as_str(),
                        "State"
                            | "PropertyChanges"
                            | "Transition"
                            | "AnimatedImage"
                            | "NumberAnimation"
                            | "ColorAnimation"
                            | "PropertyAnimation"
                            | "SequentialAnimation"
                            | "ParallelAnimation"
                    )
                {
                    continue;
                }
                if child_obj
                    .property("focus")
                    .map(|p| p.value.is_truthy())
                    .unwrap_or(false)
                {
                    if engine.is_focus_scope(*child) {
                        if let Some(inner) = descendant_with_focus(engine, *child, depth + 1) {
                            return Some(inner);
                        }
                    }
                    return Some(*child);
                }
                if let Some(inner) = descendant_with_focus(engine, *child, depth + 1) {
                    return Some(inner);
                }
            }
            None
        }
        fn first_focusable(engine: &Engine, object: ObjectId, depth: usize) -> Option<ObjectId> {
            if depth > 128 {
                return None;
            }
            let obj = engine.objects.get(&object)?;
            for child in &obj.children {
                let Some(child_obj) = engine.objects.get(child) else {
                    continue;
                };
                if child_obj.destroyed {
                    continue;
                }
                let type_name = child_obj.type_name.as_str();
                if matches!(
                    type_name,
                    "State" | "PropertyChanges" | "Transition" | "Keys"
                ) {
                    continue;
                }
                if child_obj
                    .property("activeFocusOnTab")
                    .map(|p| p.value.is_truthy())
                    .unwrap_or(false)
                    || is_text_input_type(type_name)
                {
                    return Some(*child);
                }
                if engine.is_focus_scope(*child) {
                    if let Some(inner) = first_focusable(engine, *child, depth + 1) {
                        return Some(inner);
                    }
                }
            }
            None
        }
        descendant_with_focus(self, scope, 0).or_else(|| first_focusable(self, scope, 0))
    }

    fn focus_ancestors(&self, item: ObjectId) -> Vec<ObjectId> {
        let mut out = Vec::new();
        let mut cursor = Some(item);
        let mut guard = 0;
        while let Some(id) = cursor {
            guard += 1;
            if guard > 256 {
                break;
            }
            out.push(id);
            cursor = self.objects.get(&id).and_then(|obj| obj.parent);
        }
        out
    }

    fn update_active_focus_items(&mut self, focused: Option<ObjectId>) {
        let ancestors: HashSet<ObjectId> = focused
            .map(|item| self.focus_ancestors(item).into_iter().collect())
            .unwrap_or_default();
        let ids: Vec<ObjectId> = self
            .objects
            .values()
            .filter(|obj| !obj.destroyed && obj.property_index("activeFocusItem").is_some())
            .map(|obj| obj.id)
            .collect();
        let prev_behavior = self.behavior_bypass;
        self.behavior_bypass = true;
        for id in ids {
            let value = match focused {
                Some(item) if ancestors.contains(&id) => QmlValue::Object(item),
                _ => QmlValue::Null,
            };
            let _ = self.assign_named_property(id, "activeFocusItem", value, false, false);
        }
        self.behavior_bypass = prev_behavior;
    }

    fn set_active_focus_internal(&mut self, target: Option<ObjectId>) {
        if self.focus_updating {
            return;
        }
        let target = target.filter(|id| self.objects.get(id).is_some_and(|o| !o.destroyed));
        if self.active_focus == target {
            return;
        }
        let previous = self.active_focus;
        let new_ancestors: HashSet<ObjectId> = target
            .map(|item| self.focus_ancestors(item).into_iter().collect())
            .unwrap_or_default();
        self.focus_updating = true;
        let prev_behavior = self.behavior_bypass;
        self.behavior_bypass = true;
        let ids: Vec<ObjectId> = self
            .objects
            .values()
            .filter(|obj| !obj.destroyed)
            .map(|obj| obj.id)
            .collect();
        for id in &ids {
            let Some(obj) = self.objects.get(id) else {
                continue;
            };
            let is_scope = self.is_focus_scope(*id);
            let should_active = target.is_some_and(|target_id| {
                target_id == *id || (is_scope && new_ancestors.contains(id))
            });
            if obj.property_index("activeFocus").is_some()
                && obj
                    .property("activeFocus")
                    .map(|p| p.value.is_truthy())
                    .unwrap_or(false)
                    != should_active
            {
                let _ = self.assign_named_property(
                    *id,
                    "activeFocus",
                    QmlValue::Bool(should_active),
                    false,
                    false,
                );
            }
        }
        if let Some(old) = previous {
            if target != Some(old) {
                if self.objects.get(&old).is_some_and(|obj| !obj.destroyed) {
                    let _ = self.assign_named_property(
                        old,
                        "focus",
                        QmlValue::Bool(false),
                        false,
                        false,
                    );
                }
            }
        }
        if let Some(new) = target {
            if self.objects.get(&new).is_some_and(|obj| !obj.destroyed) {
                if self
                    .objects
                    .get(&new)
                    .and_then(|obj| obj.property("focus"))
                    .map(|p| !p.value.is_truthy())
                    .unwrap_or(false)
                {
                    let _ = self.assign_named_property(
                        new,
                        "focus",
                        QmlValue::Bool(true),
                        false,
                        false,
                    );
                }
            }
        }
        self.behavior_bypass = prev_behavior;
        self.active_focus = target;
        self.focus_updating = false;
        self.update_active_focus_items(target);
        if let Some(old) = previous {
            if target != Some(old) {
                self.refresh_text_input_display(old);
                if self
                    .objects
                    .get(&old)
                    .is_some_and(|obj| is_text_input_type(&obj.type_name) && !obj.destroyed)
                {
                    let acceptable = self.quick_bool(old, "acceptableInput", true);
                    let _ = self.assign_named_property(
                        old,
                        "cursorVisible",
                        QmlValue::Bool(false),
                        false,
                        false,
                    );
                    if acceptable {
                        self.pending_signals.push_back(PendingSignal {
                            object: old,
                            signal: "editingFinished".to_string(),
                            args: Vec::new(),
                        });
                    }
                }
            }
        }
        if let Some(new) = target {
            self.refresh_text_input_display(new);
            if self
                .objects
                .get(&new)
                .is_some_and(|obj| is_text_input_type(&obj.type_name) && !obj.destroyed)
            {
                let _ = self.assign_named_property(
                    new,
                    "cursorVisible",
                    QmlValue::Bool(true),
                    false,
                    false,
                );
            }
        }
        match target {
            Some(item) => self.note_object_dirty(item),
            None => self.mark_frame_dirty(),
        }
    }

    pub(crate) fn request_active_focus(&mut self, item: ObjectId) {
        if self.focus_updating {
            return;
        }
        if !self.objects.get(&item).is_some_and(|obj| !obj.destroyed) {
            return;
        }
        let target = if self.is_focus_scope(item) {
            self.find_focus_child(item).unwrap_or(item)
        } else {
            item
        };
        self.set_active_focus_internal(Some(target));
    }

    pub(crate) fn release_focus(&mut self, item: ObjectId) {
        if self.focus_updating {
            return;
        }
        let Some(current) = self.active_focus else {
            return;
        };
        let descendants = self.focus_ancestors(current);
        if current == item || descendants.contains(&item) {
            self.set_active_focus_internal(None);
        }
    }

    pub fn force_active_focus(&mut self, item: ObjectId, _reason: Option<QmlValue>) {
        self.request_active_focus(item);
    }

    pub fn active_focus_item(&self) -> Option<ObjectId> {
        self.active_focus
            .filter(|id| self.objects.get(id).is_some_and(|obj| !obj.destroyed))
    }

    pub fn set_active_focus_item(&mut self, item: Option<ObjectId>) {
        match item {
            Some(id) => self.request_active_focus(id),
            None => self.set_active_focus_internal(None),
        }
    }

    /// Tab focus chain in document order (items with `activeFocusOnTab`).
    pub fn focus_chain(&self) -> Vec<ObjectId> {
        fn walk(engine: &Engine, object: ObjectId, out: &mut Vec<ObjectId>, depth: usize) {
            if depth > 128 {
                return;
            }
            let Some(obj) = engine.objects.get(&object) else {
                return;
            };
            if obj.destroyed {
                return;
            }
            if obj
                .property("activeFocusOnTab")
                .map(|p| p.value.is_truthy())
                .unwrap_or(false)
                && obj
                    .property("visible")
                    .map(|p| p.value.is_truthy())
                    .unwrap_or(true)
                && obj
                    .property("enabled")
                    .map(|p| p.value.is_truthy())
                    .unwrap_or(true)
            {
                out.push(object);
            }
            for child in &obj.children {
                let skip = engine.objects.get(child).is_some_and(|child_obj| {
                    matches!(
                        child_obj.type_name.as_str(),
                        "State" | "PropertyChanges" | "Transition"
                    )
                });
                if !skip {
                    walk(engine, *child, out, depth + 1);
                }
            }
        }
        let mut out = Vec::new();
        if let Some(root) = self.root.filter(|id| self.objects.contains_key(id)) {
            walk(self, root, &mut out, 0);
        } else {
            let mut roots: Vec<ObjectId> = self
                .objects
                .values()
                .filter(|obj| !obj.destroyed && obj.parent.is_none())
                .map(|obj| obj.id)
                .collect();
            roots.sort();
            for root in roots {
                walk(self, root, &mut out, 0);
            }
        }
        out
    }

    pub fn next_item_in_focus_chain(&self, from: ObjectId, forward: bool) -> Option<ObjectId> {
        let chain = self.focus_chain();
        if chain.is_empty() {
            return None;
        }
        let position = chain.iter().position(|id| *id == from);
        let next = match position {
            Some(index) if forward => (index + 1) % chain.len(),
            Some(index) => (index + chain.len() - 1) % chain.len(),
            None if forward => 0,
            None => chain.len() - 1,
        };
        chain.get(next).copied()
    }

    pub fn focus_next(&mut self) -> Option<ObjectId> {
        let current = self.active_focus_item();
        let next = match current {
            Some(item) => self.next_item_in_focus_chain(item, true),
            None => self.focus_chain().first().copied(),
        };
        if let Some(item) = next {
            self.request_active_focus(item);
        }
        next
    }

    pub fn focus_previous(&mut self) -> Option<ObjectId> {
        let current = self.active_focus_item();
        let next = match current {
            Some(item) => self.next_item_in_focus_chain(item, false),
            None => self.focus_chain().last().copied(),
        };
        if let Some(item) = next {
            self.request_active_focus(item);
        }
        next
    }

    // ------------------------------------------------------------------
    // Keys attached handlers and event dispatch
    // ------------------------------------------------------------------

    fn ensure_key_event_object(&mut self) -> ObjectId {
        if let Some(id) = self.key_event_object {
            if self.objects.contains_key(&id) && !self.objects.get(&id).unwrap().destroyed {
                return id;
            }
        }
        let id = self.create_object("KeyEvent", None);
        self.key_event_object = Some(id);
        id
    }

    fn keys_group(&self, item: ObjectId) -> Option<ObjectId> {
        self.group_objects
            .get(&(item, "Keys".to_string()))
            .copied()
            .filter(|id| self.objects.contains_key(id))
            .or_else(|| {
                self.objects.get(&item).and_then(|obj| {
                    obj.property("Keys")
                        .and_then(|p| p.value.as_object())
                        .or_else(|| {
                            obj.dynamic_properties
                                .get("Keys")
                                .and_then(|v| v.as_object())
                        })
                })
            })
    }

    fn keys_enabled(&self, item: ObjectId) -> bool {
        self.keys_group(item)
            .and_then(|group| self.get_property(group, "enabled").ok())
            .map(|value| value.is_truthy())
            .unwrap_or(true)
    }

    fn keys_priority(&self, item: ObjectId) -> i64 {
        self.keys_group(item)
            .and_then(|group| self.get_property(group, "priority").ok())
            .and_then(|value| value.as_f64())
            .map(|value| value.round() as i64)
            .unwrap_or(1)
    }

    fn keys_forward_targets(&self, item: ObjectId) -> Vec<ObjectId> {
        let Some(group) = self.keys_group(item) else {
            return Vec::new();
        };
        match self.get_property(group, "forwardTo").ok() {
            Some(QmlValue::Object(id)) if self.objects.contains_key(&id) => vec![id],
            Some(QmlValue::Array(values)) => values
                .into_iter()
                .filter_map(|value| value.as_object())
                .filter(|id| self.objects.contains_key(id))
                .collect(),
            _ => Vec::new(),
        }
    }

    fn keys_specific_handler_name(key: u32) -> Option<&'static str> {
        match key {
            0x0100_0004 => Some("Keys.onReturnPressed"),
            0x0100_0005 => Some("Keys.onEnterPressed"),
            32 => Some("Keys.onSpacePressed"),
            0x0100_0000 => Some("Keys.onEscapePressed"),
            0x0100_0001 => Some("Keys.onTabPressed"),
            0x0100_0002 => Some("Keys.onBacktabPressed"),
            0x0100_0012 => Some("Keys.onLeftPressed"),
            0x0100_0014 => Some("Keys.onRightPressed"),
            0x0100_0013 => Some("Keys.onUpPressed"),
            0x0100_0015 => Some("Keys.onDownPressed"),
            42 => Some("Keys.onAsteriskPressed"),
            _ if (48..=57).contains(&key) => match key {
                48 => Some("Keys.onDigit0Pressed"),
                49 => Some("Keys.onDigit1Pressed"),
                50 => Some("Keys.onDigit2Pressed"),
                51 => Some("Keys.onDigit3Pressed"),
                52 => Some("Keys.onDigit4Pressed"),
                53 => Some("Keys.onDigit5Pressed"),
                54 => Some("Keys.onDigit6Pressed"),
                55 => Some("Keys.onDigit7Pressed"),
                56 => Some("Keys.onDigit8Pressed"),
                57 => Some("Keys.onDigit9Pressed"),
                _ => None,
            },
            _ => None,
        }
    }

    fn dispatch_keys_handlers(
        &mut self,
        item: ObjectId,
        key: u32,
        pressed: bool,
        event_object: ObjectId,
    ) -> bool {
        if !self.objects.get(&item).is_some_and(|obj| !obj.destroyed) {
            return false;
        }
        if !self.keys_enabled(item) {
            return false;
        }
        let mut handler_names: Vec<String> = Vec::new();
        if pressed {
            if let Some(specific) = Self::keys_specific_handler_name(key) {
                handler_names.push(specific.to_string());
            }
            handler_names.push("Keys.onPressed".to_string());
        } else {
            handler_names.push("Keys.onReleased".to_string());
        }
        for name in handler_names {
            let handlers = self
                .objects
                .get(&item)
                .and_then(|obj| obj.handlers.get(&name))
                .cloned()
                .unwrap_or_default();
            if handlers.is_empty() {
                continue;
            }
            for handler in handlers {
                self.execute_handler(&handler, &[QmlValue::Object(event_object)]);
                if self.quick_bool(event_object, "accepted", false) {
                    return true;
                }
            }
        }
        self.quick_bool(event_object, "accepted", false)
    }

    fn dispatch_key_internal(&mut self, event: &KeyEvent, pressed: bool) -> bool {
        let event_object = self.ensure_key_event_object();
        let prev_behavior = self.behavior_bypass;
        self.behavior_bypass = true;
        let _ = self.assign_named_property(
            event_object,
            "key",
            QmlValue::Number(event.key as f64),
            false,
            false,
        );
        let _ = self.assign_named_property(
            event_object,
            "text",
            QmlValue::String(event.text.clone()),
            false,
            false,
        );
        let _ = self.assign_named_property(
            event_object,
            "modifiers",
            QmlValue::Number(event.modifiers as f64),
            false,
            false,
        );
        let _ = self.assign_named_property(
            event_object,
            "accepted",
            QmlValue::Bool(false),
            false,
            false,
        );
        let _ = self.assign_named_property(
            event_object,
            "isAutoRepeat",
            QmlValue::Bool(event.is_auto_repeat),
            false,
            false,
        );
        self.behavior_bypass = prev_behavior;

        if pressed && self.dispatch_shortcut_key(event) {
            return true;
        }
        let Some(focused) = self.active_focus_item() else {
            return false;
        };
        let chain = self.focus_ancestors(focused);
        let priority = self.keys_priority(focused);
        let mut accepted = false;
        if priority != 2 {
            accepted = self.dispatch_keys_handlers(focused, event.key, pressed, event_object);
        }
        if !accepted {
            for target in self.keys_forward_targets(focused) {
                accepted = self.dispatch_keys_handlers(target, event.key, pressed, event_object);
                if !accepted
                    && pressed
                    && self
                        .objects
                        .get(&target)
                        .is_some_and(|obj| is_text_input_type(&obj.type_name) && !obj.destroyed)
                {
                    accepted = self.text_input_handle_key(target, event, event_object);
                }
                if accepted {
                    break;
                }
            }
        }
        if !accepted && pressed && is_text_input_type(self.obj_type(focused)) {
            accepted = self.text_input_handle_key(focused, event, event_object);
        }
        if !accepted && priority == 2 {
            accepted = self.dispatch_keys_handlers(focused, event.key, pressed, event_object);
        }
        if !accepted {
            for ancestor in chain.iter().skip(1) {
                accepted = self.dispatch_keys_handlers(*ancestor, event.key, pressed, event_object);
                if accepted {
                    break;
                }
            }
        }
        if !accepted && pressed {
            accepted = self.handle_control_key_event(focused, event);
        }
        if !accepted && pressed {
            let (shift, _ctrl, _alt, _meta) = key_mods(event.modifiers);
            if event.key == KEY_TAB {
                if shift {
                    let _ = self.focus_previous();
                } else {
                    let _ = self.focus_next();
                }
                accepted = true;
            } else if event.key == KEY_BACKTAB {
                let _ = self.focus_previous();
                accepted = true;
            }
        }
        accepted
    }

    /// Dispatch a key press event through focus, Keys handlers and TextInput.
    pub fn dispatch_key_event(&mut self, event: KeyEvent) -> bool {
        let accepted = self.dispatch_key_internal(&event, true);
        self.flush();
        accepted
    }

    /// Dispatch a key press given raw key code, text and modifier flags.
    pub fn dispatch_key(&mut self, key: u32, text: &str, modifiers: u32) -> bool {
        let mut event = KeyEvent::new(key, modifiers);
        event.text = text.to_string();
        self.dispatch_key_event(event)
    }

    /// Alias for [`Engine::dispatch_key`].
    pub fn send_key_event(&mut self, key: u32, text: &str, modifiers: u32) -> bool {
        self.dispatch_key(key, text, modifiers)
    }

    /// Alias for [`Engine::dispatch_key`].
    pub fn send_key(&mut self, key: u32, text: &str, modifiers: u32) -> bool {
        self.dispatch_key(key, text, modifiers)
    }

    /// Alias for [`Engine::dispatch_key`].
    pub fn key_press(&mut self, key: u32, text: &str, modifiers: u32) -> bool {
        self.dispatch_key(key, text, modifiers)
    }

    /// Dispatch a key release event (Keys.onReleased).
    pub fn dispatch_key_release(&mut self, key: u32, text: &str, modifiers: u32) -> bool {
        let mut event = KeyEvent::new(key, modifiers);
        event.text = text.to_string();
        let accepted = self.dispatch_key_internal(&event, false);
        self.flush();
        accepted
    }

    /// Alias for [`Engine::dispatch_key_release`].
    pub fn send_key_release(&mut self, key: u32, text: &str, modifiers: u32) -> bool {
        self.dispatch_key_release(key, text, modifiers)
    }

    /// Alias for [`Engine::dispatch_key_release`].
    pub fn key_release(&mut self, key: u32, text: &str, modifiers: u32) -> bool {
        self.dispatch_key_release(key, text, modifiers)
    }

    // ------------------------------------------------------------------
    // TextInput editing
    // ------------------------------------------------------------------

    fn ti_assign(&mut self, object: ObjectId, name: &str, value: QmlValue, break_binding: bool) {
        let prev_behavior = self.behavior_bypass;
        self.behavior_bypass = true;
        let _ = self.assign_named_property(object, name, value, break_binding, false);
        self.behavior_bypass = prev_behavior;
    }

    fn ti_clamp_state(&mut self, object: ObjectId) {
        let text = self.quick_string(object, "text");
        let len = text.chars().count() as i64;
        let cursor = self.quick_int(object, "cursorPosition", 0).clamp(0, len);
        let mut start = self
            .quick_int(object, "selectionStart", cursor)
            .clamp(0, len);
        let mut end = self.quick_int(object, "selectionEnd", cursor).clamp(0, len);
        if self.quick_int(object, "cursorPosition", 0) != cursor {
            self.ti_assign(
                object,
                "cursorPosition",
                QmlValue::Number(cursor as f64),
                false,
            );
        }
        if start > end {
            std::mem::swap(&mut start, &mut end);
        }
        if self.quick_int(object, "selectionStart", start) != start {
            self.ti_assign(
                object,
                "selectionStart",
                QmlValue::Number(start as f64),
                false,
            );
        }
        if self.quick_int(object, "selectionEnd", end) != end {
            self.ti_assign(object, "selectionEnd", QmlValue::Number(end as f64), false);
        }
    }

    fn ti_selected_text(&self, object: ObjectId) -> String {
        let text = self.quick_string(object, "text");
        let len = text.chars().count() as i64;
        let start = self.quick_int(object, "selectionStart", 0).clamp(0, len) as usize;
        let end = self.quick_int(object, "selectionEnd", 0).clamp(0, len) as usize;
        if start == end {
            return String::new();
        }
        let (lo, hi) = if start < end {
            (start, end)
        } else {
            (end, start)
        };
        text.chars().skip(lo).take(hi - lo).collect()
    }

    fn ti_validator_accepts(&mut self, validator: ObjectId, candidate: &str) -> bool {
        if !self.objects.contains_key(&validator) {
            return true;
        }
        let args = vec![QmlValue::String(candidate.to_string())];
        let result = if let Some(result) = self.call_method(validator, "validate", &args) {
            match result {
                Ok(value) => Some(value),
                Err(_) => None,
            }
        } else if self.function_def(validator, "validate").is_some() {
            self.invoke(validator, "validate", args).ok()
        } else {
            None
        };
        match result {
            Some(QmlValue::Number(state)) => state.round() == 0.0,
            Some(QmlValue::Bool(ok)) => ok,
            _ => true,
        }
    }

    fn ti_acceptable_input(&mut self, object: ObjectId, text: &str) -> bool {
        let max_length = self.quick_int(object, "maxLength", 32767).max(0) as usize;
        if text.chars().count() > max_length {
            return false;
        }
        let mask = self.quick_string(object, "inputMask");
        if !mask.is_empty() && !input_mask_complete(text, &mask) {
            return false;
        }
        let validator = self
            .get_property(object, "validator")
            .ok()
            .and_then(|value| value.as_object());
        if let Some(validator) = validator {
            if !self.ti_validator_accepts(validator, text) {
                return false;
            }
        }
        true
    }

    fn ti_display_text(&self, object: ObjectId) -> String {
        let text = self.quick_string(object, "text");
        let echo = self.quick_int(object, "echoMode", 0);
        let mask_char = self
            .quick_string(object, "passwordCharacter")
            .chars()
            .next()
            .unwrap_or('*');
        match echo {
            1 => text.chars().map(|_| mask_char).collect(),
            2 => String::new(),
            3 => {
                if self.quick_bool(object, "activeFocus", false) {
                    text
                } else {
                    text.chars().map(|_| mask_char).collect()
                }
            }
            _ => text,
        }
    }

    fn refresh_text_input_display(&mut self, object: ObjectId) {
        if !self
            .objects
            .get(&object)
            .is_some_and(|obj| is_text_input_type(&obj.type_name) && !obj.destroyed)
        {
            return;
        }
        let display = self.ti_display_text(object);
        let text = self.quick_string(object, "text");
        let acceptable = self.ti_acceptable_input(object, &text);
        let was_internal = self.text_input_internal.insert(object);
        let prev_behavior = self.behavior_bypass;
        self.behavior_bypass = true;
        let _ = self.assign_named_property(
            object,
            "displayText",
            QmlValue::String(display),
            false,
            false,
        );
        let acceptable_bound = self
            .property_id(object, "acceptableInput")
            .is_some_and(|pid| self.target_bindings.contains_key(&pid));
        if !acceptable_bound {
            let _ = self.assign_named_property(
                object,
                "acceptableInput",
                QmlValue::Bool(acceptable),
                false,
                false,
            );
        }
        self.behavior_bypass = prev_behavior;
        if !was_internal {
            self.text_input_internal.remove(&object);
        }
    }

    fn refresh_text_input_derived(&mut self, object: ObjectId) {
        if !self
            .objects
            .get(&object)
            .is_some_and(|obj| is_text_input_type(&obj.type_name) && !obj.destroyed)
        {
            return;
        }
        let selected = self.ti_selected_text(object);
        let display = self.ti_display_text(object);
        let text = self.quick_string(object, "text");
        let acceptable = self.ti_acceptable_input(object, &text);
        let was_internal = self.text_input_internal.insert(object);
        let prev_behavior = self.behavior_bypass;
        self.behavior_bypass = true;
        let _ = self.assign_named_property(
            object,
            "selectedText",
            QmlValue::String(selected),
            false,
            false,
        );
        let _ = self.assign_named_property(
            object,
            "displayText",
            QmlValue::String(display),
            false,
            false,
        );
        let acceptable_bound = self
            .property_id(object, "acceptableInput")
            .is_some_and(|pid| self.target_bindings.contains_key(&pid));
        if !acceptable_bound {
            let _ = self.assign_named_property(
                object,
                "acceptableInput",
                QmlValue::Bool(acceptable),
                false,
                false,
            );
        }
        self.behavior_bypass = prev_behavior;
        if !was_internal {
            self.text_input_internal.remove(&object);
        }
    }

    pub(crate) fn on_text_input_property_changed(&mut self, object: ObjectId, prop_name: &str) {
        if !self
            .objects
            .get(&object)
            .is_some_and(|obj| is_text_input_type(&obj.type_name) && !obj.destroyed)
        {
            return;
        }
        if matches!(
            prop_name,
            "selectedText" | "displayText" | "acceptableInput" | "selectionStart" | "selectionEnd"
        ) && !self.text_input_internal.contains(&object)
        {
            if prop_name == "selectionStart" || prop_name == "selectionEnd" {
                // Selection updates still need to refresh selectedText.
            } else {
                return;
            }
        }
        let was_internal = self.text_input_internal.insert(object);
        let len = self.quick_string(object, "text").chars().count() as i64;
        match prop_name {
            "text" => {
                let cursor = self.quick_int(object, "cursorPosition", 0).clamp(0, len);
                let start = self
                    .quick_int(object, "selectionStart", cursor)
                    .clamp(0, len);
                let end = self.quick_int(object, "selectionEnd", cursor).clamp(0, len);
                self.ti_assign(
                    object,
                    "cursorPosition",
                    QmlValue::Number(cursor as f64),
                    false,
                );
                self.ti_assign(
                    object,
                    "selectionStart",
                    QmlValue::Number(start as f64),
                    false,
                );
                self.ti_assign(object, "selectionEnd", QmlValue::Number(end as f64), false);
            }
            "cursorPosition" => {
                let cursor = self.quick_int(object, "cursorPosition", 0).clamp(0, len);
                self.ti_assign(
                    object,
                    "cursorPosition",
                    QmlValue::Number(cursor as f64),
                    false,
                );
                self.ti_assign(
                    object,
                    "selectionStart",
                    QmlValue::Number(cursor as f64),
                    false,
                );
                self.ti_assign(
                    object,
                    "selectionEnd",
                    QmlValue::Number(cursor as f64),
                    false,
                );
            }
            "selectionStart" | "selectionEnd" => {
                let start = self.quick_int(object, "selectionStart", 0).clamp(0, len);
                let end = self.quick_int(object, "selectionEnd", 0).clamp(0, len);
                self.ti_assign(
                    object,
                    "selectionStart",
                    QmlValue::Number(start as f64),
                    false,
                );
                self.ti_assign(object, "selectionEnd", QmlValue::Number(end as f64), false);
                let cursor = self.quick_int(object, "cursorPosition", 0);
                let (lo, hi) = if start <= end {
                    (start, end)
                } else {
                    (end, start)
                };
                if cursor < lo || cursor > hi {
                    let new_cursor = if prop_name == "selectionStart" {
                        end
                    } else {
                        start
                    };
                    self.ti_assign(
                        object,
                        "cursorPosition",
                        QmlValue::Number(new_cursor as f64),
                        false,
                    );
                }
            }
            "maxLength" => {
                let max = self.quick_int(object, "maxLength", 32767).max(0) as usize;
                let text = self.quick_string(object, "text");
                if text.chars().count() > max {
                    let short: String = text.chars().take(max).collect();
                    self.ti_assign(object, "text", QmlValue::String(short), false);
                    self.ti_clamp_state(object);
                }
            }
            _ => {}
        }
        self.refresh_text_input_derived(object);
        if !was_internal {
            self.text_input_internal.remove(&object);
        }
    }

    fn ti_apply_text_state(
        &mut self,
        object: ObjectId,
        new_text: String,
        cursor: usize,
        selection_start: usize,
        selection_end: usize,
        emit_edited: bool,
    ) {
        let old_text = self.quick_string(object, "text");
        let changed = old_text != new_text;
        let was_internal = self.text_input_internal.insert(object);
        if changed {
            self.ti_assign(object, "text", QmlValue::String(new_text.clone()), true);
        }
        self.ti_assign(
            object,
            "cursorPosition",
            QmlValue::Number(cursor as f64),
            false,
        );
        self.ti_assign(
            object,
            "selectionStart",
            QmlValue::Number(selection_start as f64),
            false,
        );
        self.ti_assign(
            object,
            "selectionEnd",
            QmlValue::Number(selection_end as f64),
            false,
        );
        let selected = self.ti_selected_text(object);
        self.ti_assign(object, "selectedText", QmlValue::String(selected), false);
        let display = self.ti_display_text(object);
        self.ti_assign(object, "displayText", QmlValue::String(display), false);
        let acceptable_bound = self
            .property_id(object, "acceptableInput")
            .is_some_and(|pid| self.target_bindings.contains_key(&pid));
        if !acceptable_bound {
            let acceptable = self.ti_acceptable_input(object, &new_text);
            self.ti_assign(object, "acceptableInput", QmlValue::Bool(acceptable), false);
        }
        if !was_internal {
            self.text_input_internal.remove(&object);
        }
        if changed && emit_edited {
            self.pending_signals.push_back(PendingSignal {
                object,
                signal: "textEdited".to_string(),
                args: vec![QmlValue::String(new_text)],
            });
        }
        self.note_object_dirty(object);
    }

    fn ti_replace_range(
        &mut self,
        object: ObjectId,
        start: usize,
        end: usize,
        replacement: &str,
        from_user: bool,
    ) -> bool {
        let text = self.quick_string(object, "text");
        let chars: Vec<char> = text.chars().collect();
        let len = chars.len();
        let start = start.min(len);
        let end = end.min(len).max(start);
        let max_length = self.quick_int(object, "maxLength", 32767).max(0) as usize;
        let mask = self.quick_string(object, "inputMask");
        let mut replacement_chars: Vec<char> = replacement.chars().collect();
        if !mask.is_empty() && !replacement_chars.is_empty() && end == start {
            let mask_chars: Vec<char> = mask.chars().take_while(|ch| *ch != ';').collect();
            let mut formatted = Vec::new();
            let mut mpos = start;
            let mut rpos = 0usize;
            while rpos < replacement_chars.len() && mpos < mask_chars.len() {
                let mask_ch = mask_chars[mpos];
                if input_mask_is_placeholder(mask_ch) {
                    formatted.push(replacement_chars[rpos]);
                    rpos += 1;
                    mpos += 1;
                } else if replacement_chars[rpos] == mask_ch {
                    formatted.push(mask_ch);
                    rpos += 1;
                    mpos += 1;
                } else {
                    formatted.push(mask_ch);
                    mpos += 1;
                }
            }
            while rpos < replacement_chars.len() {
                formatted.push(replacement_chars[rpos]);
                rpos += 1;
            }
            replacement_chars = formatted;
        }
        let base_len = len - (end - start);
        if base_len + replacement_chars.len() > max_length {
            let available = max_length.saturating_sub(base_len);
            replacement_chars.truncate(available);
        }
        let mut candidate: Vec<char> = Vec::with_capacity(len + replacement_chars.len());
        candidate.extend_from_slice(&chars[..start]);
        candidate.extend_from_slice(&replacement_chars);
        candidate.extend_from_slice(&chars[end..]);
        let candidate_text: String = candidate.iter().collect();
        if !mask.is_empty() && !input_mask_prefix_ok(&candidate_text, &mask) {
            return false;
        }
        let validator = self
            .get_property(object, "validator")
            .ok()
            .and_then(|value| value.as_object());
        if let Some(validator) = validator {
            // Allow intermediate states; reject only Invalid (2).
            let args = vec![QmlValue::String(candidate_text.clone())];
            let result = if let Some(result) = self.call_method(validator, "validate", &args) {
                result.ok()
            } else if self.function_def(validator, "validate").is_some() {
                self.invoke(validator, "validate", args).ok()
            } else {
                None
            };
            if let Some(QmlValue::Number(state)) = result {
                if state.round() == 2.0 {
                    return false;
                }
            }
        }
        let cursor = start + replacement_chars.len();
        self.ti_apply_text_state(object, candidate_text, cursor, cursor, cursor, from_user);
        true
    }

    fn text_input_handle_key(
        &mut self,
        object: ObjectId,
        event: &KeyEvent,
        _event_object: ObjectId,
    ) -> bool {
        let (shift, ctrl, alt, meta) = key_mods(event.modifiers);
        let read_only = self.quick_bool(object, "readOnly", false);
        let text = self.quick_string(object, "text");
        let chars: Vec<char> = text.chars().collect();
        let len = chars.len();
        let cursor = self
            .quick_int(object, "cursorPosition", 0)
            .clamp(0, len as i64) as usize;
        let mut sel_start = self
            .quick_int(object, "selectionStart", 0)
            .clamp(0, len as i64) as usize;
        let mut sel_end = self
            .quick_int(object, "selectionEnd", 0)
            .clamp(0, len as i64) as usize;
        if sel_start > sel_end {
            std::mem::swap(&mut sel_start, &mut sel_end);
        }
        let has_selection = sel_start != sel_end;

        if ctrl || meta {
            return match event.key {
                65 => {
                    // Ctrl+A
                    self.text_input_select_range(object, 0, len as i64);
                    true
                }
                67 => {
                    // Ctrl+C
                    let selected = self.ti_selected_text(object);
                    if !selected.is_empty() {
                        self.clipboard_set(selected);
                    }
                    true
                }
                88 => {
                    // Ctrl+X
                    let selected = self.ti_selected_text(object);
                    if !selected.is_empty() {
                        self.clipboard_set(selected);
                        if !read_only {
                            self.ti_replace_range(object, sel_start, sel_end, "", true);
                        }
                    }
                    true
                }
                86 => {
                    // Ctrl+V
                    if !read_only {
                        let clip = self.clipboard_get();
                        if !clip.is_empty() {
                            self.ti_replace_range(object, sel_start, sel_end, &clip, true);
                        }
                    }
                    true
                }
                _ => false,
            };
        }
        if alt {
            return false;
        }
        if !shift && event.key == KEY_ESCAPE {
            return false;
        }
        match event.key {
            KEY_BACKSPACE => {
                if !read_only {
                    if has_selection {
                        self.ti_replace_range(object, sel_start, sel_end, "", true);
                    } else if cursor > 0 {
                        self.ti_replace_range(object, cursor - 1, cursor, "", true);
                    }
                }
                true
            }
            KEY_DELETE => {
                if !read_only {
                    if has_selection {
                        self.ti_replace_range(object, sel_start, sel_end, "", true);
                    } else if cursor < len {
                        self.ti_replace_range(object, cursor, cursor + 1, "", true);
                    }
                }
                true
            }
            KEY_LEFT => {
                let anchor = if has_selection { sel_start } else { cursor };
                let new_cursor = if has_selection && !shift {
                    sel_start
                } else {
                    cursor.saturating_sub(1)
                };
                if shift {
                    let (s, e) = if anchor <= new_cursor {
                        (anchor, new_cursor)
                    } else {
                        (new_cursor, anchor)
                    };
                    self.ti_apply_text_state(object, text, new_cursor, s, e, false);
                } else {
                    self.ti_apply_text_state(
                        object, text, new_cursor, new_cursor, new_cursor, false,
                    );
                }
                true
            }
            KEY_RIGHT => {
                let anchor = if has_selection { sel_end } else { cursor };
                let new_cursor = if has_selection && !shift {
                    sel_end
                } else {
                    (cursor + 1).min(len)
                };
                if shift {
                    let (s, e) = if anchor <= new_cursor {
                        (anchor, new_cursor)
                    } else {
                        (new_cursor, anchor)
                    };
                    self.ti_apply_text_state(object, text, new_cursor, s, e, false);
                } else {
                    self.ti_apply_text_state(
                        object, text, new_cursor, new_cursor, new_cursor, false,
                    );
                }
                true
            }
            KEY_HOME => {
                let new_cursor = 0;
                if shift {
                    let (s, e) = if cursor <= new_cursor {
                        (cursor, new_cursor)
                    } else {
                        (new_cursor, cursor)
                    };
                    self.ti_apply_text_state(object, text, new_cursor, s, e, false);
                } else {
                    self.ti_apply_text_state(object, text, 0, 0, 0, false);
                }
                true
            }
            KEY_END => {
                let new_cursor = len;
                if shift {
                    let (s, e) = if cursor <= new_cursor {
                        (cursor, new_cursor)
                    } else {
                        (new_cursor, cursor)
                    };
                    self.ti_apply_text_state(object, text, new_cursor, s, e, false);
                } else {
                    self.ti_apply_text_state(object, text, len, len, len, false);
                }
                true
            }
            KEY_RETURN | KEY_ENTER => {
                let acceptable = self.quick_bool(object, "acceptableInput", true);
                if acceptable {
                    self.pending_signals.push_back(PendingSignal {
                        object,
                        signal: "accepted".to_string(),
                        args: Vec::new(),
                    });
                    self.pending_signals.push_back(PendingSignal {
                        object,
                        signal: "editingFinished".to_string(),
                        args: Vec::new(),
                    });
                }
                true
            }
            KEY_TAB | KEY_BACKTAB => false,
            _ => {
                let mut insert = if !event.text.is_empty() {
                    event.text.clone()
                } else if (32..=126).contains(&event.key) {
                    char::from_u32(event.key)
                        .map(|ch| ch.to_string())
                        .unwrap_or_default()
                } else {
                    String::new()
                };
                insert = insert
                    .chars()
                    .filter(|ch| !ch.is_control())
                    .collect::<String>();
                if insert.is_empty() {
                    return false;
                }
                if read_only {
                    return true;
                }
                let (start, end) = if has_selection {
                    (sel_start, sel_end)
                } else {
                    (cursor, cursor)
                };
                if self.ti_replace_range(object, start, end, &insert, true) {
                    true
                } else {
                    // Try inserting characters one at a time for paste-like
                    // multi-character text; keep intermediate validator states.
                    let mut inserted_any = false;
                    if insert.chars().count() > 1 {
                        for ch in insert.chars() {
                            let current_text = self.quick_string(object, "text");
                            let cur_len = current_text.chars().count();
                            let cur_cursor = self
                                .quick_int(object, "cursorPosition", 0)
                                .clamp(0, cur_len as i64)
                                as usize;
                            let mut start_pos = cur_cursor;
                            let mut end_pos = cur_cursor;
                            let s = self.quick_int(object, "selectionStart", 0);
                            let e = self.quick_int(object, "selectionEnd", 0);
                            if s != e {
                                start_pos = s.min(e).clamp(0, cur_len as i64) as usize;
                                end_pos = s.max(e).clamp(0, cur_len as i64) as usize;
                            }
                            if self.ti_replace_range(
                                object,
                                start_pos,
                                end_pos,
                                &ch.to_string(),
                                true,
                            ) {
                                inserted_any = true;
                            }
                        }
                    }
                    let _ = inserted_any;
                    true
                }
            }
        }
    }

    fn text_input_select_range(&mut self, object: ObjectId, start: i64, end: i64) {
        let text = self.quick_string(object, "text");
        let len = text.chars().count() as i64;
        let start = start.clamp(0, len) as usize;
        let end = end.clamp(0, len) as usize;
        let (lo, hi) = if start <= end {
            (start, end)
        } else {
            (end, start)
        };
        self.ti_apply_text_state(object, text, hi, lo, hi, false);
    }

    // ------------------------------------------------------------------
    // Geometry / hit testing / grabbing
    // ------------------------------------------------------------------

    fn item_local_to_scene(&self, item: ObjectId, x: f64, y: f64) -> (f64, f64) {
        let mut px = x;
        let mut py = y;
        let mut cursor = Some(item);
        let mut guard = 0;
        while let Some(id) = cursor {
            guard += 1;
            if guard > 256 {
                break;
            }
            let Some(obj) = self.objects.get(&id) else {
                break;
            };
            let scale = obj
                .property("scale")
                .and_then(|prop| prop.value.as_f64())
                .filter(|scale| scale.is_finite() && *scale != 0.0)
                .unwrap_or(1.0);
            let ox = obj
                .property("x")
                .and_then(|prop| prop.value.as_f64())
                .unwrap_or(0.0);
            let oy = obj
                .property("y")
                .and_then(|prop| prop.value.as_f64())
                .unwrap_or(0.0);
            px = px * scale + ox;
            py = py * scale + oy;
            cursor = obj.parent;
        }
        (px, py)
    }

    fn item_scene_to_local(&self, item: ObjectId, x: f64, y: f64) -> (f64, f64) {
        let mut chain = Vec::new();
        let mut cursor = Some(item);
        let mut guard = 0;
        while let Some(id) = cursor {
            guard += 1;
            if guard > 256 {
                break;
            }
            let Some(obj) = self.objects.get(&id) else {
                break;
            };
            chain.push(id);
            cursor = obj.parent;
        }
        let mut px = x;
        let mut py = y;
        for id in chain.into_iter().rev() {
            let Some(obj) = self.objects.get(&id) else {
                continue;
            };
            let scale = obj
                .property("scale")
                .and_then(|prop| prop.value.as_f64())
                .filter(|scale| scale.is_finite() && *scale != 0.0)
                .unwrap_or(1.0);
            let ox = obj
                .property("x")
                .and_then(|prop| prop.value.as_f64())
                .unwrap_or(0.0);
            let oy = obj
                .property("y")
                .and_then(|prop| prop.value.as_f64())
                .unwrap_or(0.0);
            px = (px - ox) / scale;
            py = (py - oy) / scale;
        }
        (px, py)
    }

    pub fn item_contains_point(&self, item: ObjectId, x: f64, y: f64) -> bool {
        let width = self.quick_number(item, "width", 0.0);
        let height = self.quick_number(item, "height", 0.0);
        if width <= 0.0 || height <= 0.0 {
            return false;
        }
        x >= 0.0 && y >= 0.0 && x < width && y < height
    }

    pub fn map_point_to_item(
        &self,
        from: ObjectId,
        to: Option<ObjectId>,
        x: f64,
        y: f64,
    ) -> (f64, f64) {
        let (sx, sy) = self.item_local_to_scene(from, x, y);
        match to {
            Some(target) => self.item_scene_to_local(target, sx, sy),
            None => (sx, sy),
        }
    }

    pub fn map_point_from_item(
        &self,
        to: ObjectId,
        from: Option<ObjectId>,
        x: f64,
        y: f64,
    ) -> (f64, f64) {
        let (sx, sy) = match from {
            Some(source) => self.item_local_to_scene(source, x, y),
            None => (x, y),
        };
        self.item_scene_to_local(to, sx, sy)
    }

    pub fn item_child_at(&self, item: ObjectId, x: f64, y: f64) -> Option<ObjectId> {
        let obj = self.objects.get(&item)?;
        let mut children: Vec<(f64, u64, ObjectId)> = obj
            .children
            .iter()
            .filter_map(|child| {
                let child_obj = self.objects.get(child)?;
                if child_obj.destroyed
                    || child_obj.property_index("width").is_none()
                    || child_obj.property_index("height").is_none()
                {
                    return None;
                }
                if !child_obj
                    .property("visible")
                    .map(|p| p.value.is_truthy())
                    .unwrap_or(true)
                {
                    return None;
                }
                let z = child_obj
                    .property("z")
                    .and_then(|p| p.value.as_f64())
                    .unwrap_or(0.0);
                Some((z, child.0, *child))
            })
            .collect();
        children.sort_by(|a, b| {
            a.0.partial_cmp(&b.0)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(a.1.cmp(&b.1))
        });
        for (_, _, child) in children.into_iter().rev() {
            let (lx, ly) = self.map_point_to_item(item, Some(child), x, y);
            if self.item_contains_point(child, lx, ly) {
                return Some(child);
            }
        }
        None
    }

    pub fn grab_item_to_image(&mut self, item: ObjectId) -> ObjectId {
        let width = self.quick_number(item, "width", 0.0);
        let height = self.quick_number(item, "height", 0.0);
        let result = self.create_object("ItemGrabResult", None);
        let url = format!("image://headless/{}.png", item.0);
        let _ = self.set_property(result, "url", QmlValue::String(url.clone()));
        let _ = self.set_property(result, "ready", QmlValue::Bool(true));
        let _ = self.set_property(result, "width", QmlValue::Number(width));
        let _ = self.set_property(result, "height", QmlValue::Number(height));
        let mut image = BTreeMap::new();
        image.insert("url".to_string(), QmlValue::String(url));
        image.insert("width".to_string(), QmlValue::Number(width));
        image.insert("height".to_string(), QmlValue::Number(height));
        let _ = self.set_property(result, "image", QmlValue::Map(image));
        result
    }

    // ------------------------------------------------------------------
    // Method dispatch for the newly implemented QtQuick methods
    // ------------------------------------------------------------------

    pub(crate) fn has_quick_method(&self, object: ObjectId, name: &str) -> bool {
        let type_name = self.obj_type(object);
        if is_text_input_type(type_name) {
            if matches!(
                name,
                "select"
                    | "selectAll"
                    | "deselect"
                    | "copy"
                    | "cut"
                    | "paste"
                    | "insert"
                    | "remove"
                    | "positionToRectangle"
            ) {
                return true;
            }
        }
        if type_name == "ItemGrabResult" && name == "saveToFile" {
            return true;
        }
        matches!(
            name,
            "forceActiveFocus"
                | "nextItemInFocusChain"
                | "contains"
                | "mapToItem"
                | "mapFromItem"
                | "childAt"
                | "grabToImage"
        )
    }

    pub(crate) fn call_quick_method(
        &mut self,
        object: ObjectId,
        name: &str,
        args: &[QmlValue],
    ) -> Option<Result<QmlValue, JsError>> {
        let type_name = self.obj_type(object).to_string();
        self.record_quick_method_dependencies(object, name, args);
        if is_text_input_type(&type_name) {
            match name {
                "select" => {
                    let start = args.first().and_then(QmlValue::as_f64).unwrap_or(0.0);
                    let end = args.get(1).and_then(QmlValue::as_f64).unwrap_or(start);
                    self.text_input_select_range(object, start as i64, end as i64);
                    return Some(Ok(QmlValue::Undefined));
                }
                "selectAll" => {
                    let len = self.quick_string(object, "text").chars().count() as i64;
                    self.text_input_select_range(object, 0, len as i64);
                    return Some(Ok(QmlValue::Undefined));
                }
                "deselect" => {
                    let cursor = self.quick_int(object, "cursorPosition", 0);
                    let text = self.quick_string(object, "text");
                    self.ti_apply_text_state(
                        object,
                        text,
                        cursor.max(0) as usize,
                        cursor.max(0) as usize,
                        cursor.max(0) as usize,
                        false,
                    );
                    return Some(Ok(QmlValue::Undefined));
                }
                "copy" => {
                    let selected = self.ti_selected_text(object);
                    if !selected.is_empty() {
                        self.clipboard_set(selected);
                    }
                    return Some(Ok(QmlValue::Undefined));
                }
                "cut" => {
                    let selected = self.ti_selected_text(object);
                    if !selected.is_empty() {
                        self.clipboard_set(selected);
                        if !self.quick_bool(object, "readOnly", false) {
                            let start = self.quick_int(object, "selectionStart", 0).max(0) as usize;
                            let end = self.quick_int(object, "selectionEnd", 0).max(0) as usize;
                            let (lo, hi) = if start <= end {
                                (start, end)
                            } else {
                                (end, start)
                            };
                            self.ti_replace_range(object, lo, hi, "", true);
                        }
                    }
                    return Some(Ok(QmlValue::Undefined));
                }
                "paste" => {
                    if !self.quick_bool(object, "readOnly", false) {
                        let clip = self.clipboard_get();
                        if !clip.is_empty() {
                            let start = self.quick_int(object, "selectionStart", 0).max(0) as usize;
                            let end = self.quick_int(object, "selectionEnd", 0).max(0) as usize;
                            let (lo, hi) = if start <= end {
                                (start, end)
                            } else {
                                (end, start)
                            };
                            let cursor =
                                self.quick_int(object, "cursorPosition", 0).max(0) as usize;
                            let (s, e) = if lo != hi { (lo, hi) } else { (cursor, cursor) };
                            self.ti_replace_range(object, s, e, &clip, true);
                        }
                    }
                    return Some(Ok(QmlValue::Undefined));
                }
                "insert" => {
                    let position = args
                        .first()
                        .and_then(QmlValue::as_f64)
                        .unwrap_or(0.0)
                        .max(0.0) as usize;
                    let text = args.get(1).map(QmlValue::to_js_string).unwrap_or_default();
                    if !self.quick_bool(object, "readOnly", false) {
                        let old_cursor =
                            self.quick_int(object, "cursorPosition", 0).max(0) as usize;
                        let ok = self.ti_replace_range(object, position, position, &text, false);
                        if ok {
                            let inserted_len = text.chars().count();
                            let new_cursor = if old_cursor >= position {
                                old_cursor + inserted_len
                            } else {
                                old_cursor
                            };
                            let current_text = self.quick_string(object, "text");
                            self.ti_apply_text_state(
                                object,
                                current_text,
                                new_cursor,
                                new_cursor,
                                new_cursor,
                                false,
                            );
                        }
                    }
                    return Some(Ok(QmlValue::Undefined));
                }
                "remove" => {
                    let start = args
                        .first()
                        .and_then(QmlValue::as_f64)
                        .unwrap_or(0.0)
                        .max(0.0) as usize;
                    let end = args
                        .get(1)
                        .and_then(QmlValue::as_f64)
                        .unwrap_or(start as f64)
                        .max(0.0) as usize;
                    if !self.quick_bool(object, "readOnly", false) {
                        let (lo, hi) = if start <= end {
                            (start, end)
                        } else {
                            (end, start)
                        };
                        self.ti_replace_range(object, lo, hi, "", false);
                    }
                    return Some(Ok(QmlValue::Undefined));
                }
                "positionToRectangle" => {
                    let position = args
                        .first()
                        .and_then(QmlValue::as_f64)
                        .unwrap_or_else(|| self.quick_int(object, "cursorPosition", 0) as f64)
                        .max(0.0);
                    let font_size = self
                        .group_objects
                        .get(&(object, "font".to_string()))
                        .and_then(|group| self.get_property(*group, "pixelSize").ok())
                        .and_then(|value| value.as_f64())
                        .filter(|value| *value > 0.0)
                        .unwrap_or(16.0);
                    let char_width = (font_size * 0.6).max(1.0);
                    let mut rect = BTreeMap::new();
                    rect.insert("x".to_string(), QmlValue::Number(position * char_width));
                    rect.insert("y".to_string(), QmlValue::Number(0.0));
                    rect.insert("width".to_string(), QmlValue::Number(char_width));
                    rect.insert(
                        "height".to_string(),
                        QmlValue::Number((font_size * 1.2).max(1.0)),
                    );
                    return Some(Ok(QmlValue::Map(rect)));
                }
                _ => {}
            }
        }
        if type_name == "ItemGrabResult" && name == "saveToFile" {
            return Some(Ok(QmlValue::Bool(true)));
        }
        match name {
            "forceActiveFocus" => {
                let reason = args.first().cloned();
                self.force_active_focus(object, reason);
                Some(Ok(QmlValue::Undefined))
            }
            "nextItemInFocusChain" => {
                let forward = args.first().map(QmlValue::is_truthy).unwrap_or(true);
                let next = self.next_item_in_focus_chain(object, forward);
                Some(Ok(next.map(QmlValue::Object).unwrap_or(QmlValue::Null)))
            }
            "contains" => {
                let x = args.first().and_then(QmlValue::as_f64).unwrap_or(0.0);
                let y = args.get(1).and_then(QmlValue::as_f64).unwrap_or(0.0);
                Some(Ok(QmlValue::Bool(self.item_contains_point(object, x, y))))
            }
            "mapToItem" => {
                let target = args.first().and_then(QmlValue::as_object);
                let x = args.get(1).and_then(QmlValue::as_f64).unwrap_or(0.0);
                let y = args.get(2).and_then(QmlValue::as_f64).unwrap_or(0.0);
                let (mx, my) = self.map_point_to_item(object, target, x, y);
                let mut map = BTreeMap::new();
                map.insert("x".to_string(), QmlValue::Number(mx));
                map.insert("y".to_string(), QmlValue::Number(my));
                Some(Ok(QmlValue::Map(map)))
            }
            "mapFromItem" => {
                let source = args.first().and_then(QmlValue::as_object);
                let x = args.get(1).and_then(QmlValue::as_f64).unwrap_or(0.0);
                let y = args.get(2).and_then(QmlValue::as_f64).unwrap_or(0.0);
                let (mx, my) = self.map_point_from_item(object, source, x, y);
                let mut map = BTreeMap::new();
                map.insert("x".to_string(), QmlValue::Number(mx));
                map.insert("y".to_string(), QmlValue::Number(my));
                Some(Ok(QmlValue::Map(map)))
            }
            "childAt" => {
                let x = args.first().and_then(QmlValue::as_f64).unwrap_or(0.0);
                let y = args.get(1).and_then(QmlValue::as_f64).unwrap_or(0.0);
                let child = self.item_child_at(object, x, y);
                Some(Ok(child.map(QmlValue::Object).unwrap_or(QmlValue::Null)))
            }
            "grabToImage" => {
                let result = self.grab_item_to_image(object);
                Some(Ok(QmlValue::Object(result)))
            }
            _ => None,
        }
    }
}

fn parse_preload_file(
    path: &Path,
) -> Option<(PathBuf, Option<std::time::SystemTime>, u64, Document)> {
    let metadata = std::fs::metadata(path).ok();
    let modified = metadata.as_ref().and_then(|meta| meta.modified().ok());
    let len_hint = metadata.as_ref().map(|meta| meta.len());
    let source = std::fs::read_to_string(path).ok()?;
    let document = parse_str(&source).ok()?;
    Some((
        path.to_path_buf(),
        modified,
        len_hint.unwrap_or(source.len() as u64),
        document,
    ))
}

fn collect_qml_files(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > 4 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    paths.sort();
    for path in paths {
        let Ok(file_type) = std::fs::metadata(&path).map(|meta| meta.file_type()) else {
            continue;
        };
        if file_type.is_dir() {
            collect_qml_files(&path, depth + 1, out);
        } else if file_type.is_file()
            && path.extension().and_then(|ext| ext.to_str()) == Some("qml")
        {
            out.push(path);
        }
    }
}

fn is_text_input_type(type_name: &str) -> bool {
    matches!(type_name, "TextInput" | "TextField" | "TextArea")
}
