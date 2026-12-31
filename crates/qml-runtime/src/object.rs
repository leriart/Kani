//! Object model, type metadata and registry.

use crate::fast_hash::FastMap;
use std::collections::HashMap;
use std::rc::Rc;
use std::fmt;

use qml_syntax::{ObjectDecl, PropertyKind};

use crate::value::QmlValue;

/// Stable identifier of an object in an [`crate::Engine`] arena.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ObjectId(pub u64);

impl fmt::Display for ObjectId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{}", self.0)
    }
}

/// Identifier of a property slot on an object in an engine arena.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PropertyId {
    pub object: ObjectId,
    pub index: u32,
}

impl fmt::Display for PropertyId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.object, self.index)
    }
}

/// Identifier of a component lexical scope (ids and inline components).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ScopeId(pub u64);

/// Runtime behavior attached to a registered built-in type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BuiltinKind {
    /// Plain QML object (QtObject, Item or a user-registered type).
    Generic,
    /// QML `Timer`.
    Timer,
    /// QML `Connections`.
    Connections,
    /// QML `Component` holding a template.
    Component,
    /// Basic property animation (`NumberAnimation`/`PropertyAnimation`).
    Animation,
    /// Declarative `Binding { target; property; value; when }` element.
    Binding,
    /// `Loader` / `LazyLoader`.
    Loader,
    /// `Repeater` delegate container.
    Repeater,
    /// `Instantiator` container.
    Instantiator,
    /// `ListModel`.
    ListModel,
    /// `ListElement` (only meaningful inside `ListModel`).
    ListElement,
    /// Quickshell `ObjectModel` (read-only list model of objects).
    ObjectModel,
    /// Quickshell `ScriptModel` (list model backed by a JavaScript array).
    ScriptModel,
    /// `ListView` delegate view.
    ListView,
    /// `GridView` delegate view.
    GridView,
    /// `Behavior on <property>`.
    Behavior,
    /// `SequentialAnimation` / `ParallelAnimation`.
    AnimationGroup,
    /// Synthetic `anchors` grouped property object.
    Anchors,
    /// Headless positioner/layout (`Row`, `Column`, `Grid`, `RowLayout`, `ColumnLayout`).
    Layout,
}

/// Description of one property in a type declaration.
#[derive(Debug, Clone)]
pub struct PropertyMeta {
    pub name: String,
    pub kind: PropertyKind,
    pub default: QmlValue,
    pub readonly: bool,
}

/// Description of a signal in a type declaration.
#[derive(Debug, Clone)]
pub struct SignalMeta {
    pub name: String,
    pub params: Vec<String>,
}

/// Description of a method in a type declaration.
#[derive(Debug, Clone)]
pub struct MethodMeta {
    pub name: String,
    pub params: Vec<String>,
    pub description: String,
}

/// Metadata of a QML type in the registry.
#[derive(Debug, Clone)]
pub struct TypeMetadata {
    pub name: String,
    pub properties: Vec<PropertyMeta>,
    pub signals: Vec<SignalMeta>,
    pub methods: Vec<MethodMeta>,
    pub default_property: Option<String>,
    pub builtin: BuiltinKind,
}

impl TypeMetadata {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            properties: Vec::new(),
            signals: Vec::new(),
            methods: Vec::new(),
            default_property: None,
            builtin: BuiltinKind::Generic,
        }
    }

    pub fn with_builtin(mut self, builtin: BuiltinKind) -> Self {
        self.builtin = builtin;
        self
    }

    pub fn with_property(
        mut self,
        name: impl Into<String>,
        kind: PropertyKind,
        default: QmlValue,
    ) -> Self {
        self.properties.push(PropertyMeta {
            name: name.into(),
            kind,
            default,
            readonly: false,
        });
        self
    }

    pub fn with_readonly_property(
        mut self,
        name: impl Into<String>,
        kind: PropertyKind,
        default: QmlValue,
    ) -> Self {
        self.properties.push(PropertyMeta {
            name: name.into(),
            kind,
            default,
            readonly: true,
        });
        self
    }

    pub fn with_signal(mut self, name: impl Into<String>, params: &[&str]) -> Self {
        self.signals.push(SignalMeta {
            name: name.into(),
            params: params.iter().map(|param| param.to_string()).collect(),
        });
        self
    }

    pub fn with_method(
        mut self,
        name: impl Into<String>,
        params: &[&str],
        description: impl Into<String>,
    ) -> Self {
        self.methods.push(MethodMeta {
            name: name.into(),
            params: params.iter().map(|param| param.to_string()).collect(),
            description: description.into(),
        });
        self
    }

    pub fn with_default_property(mut self, name: impl Into<String>) -> Self {
        self.default_property = Some(name.into());
        self
    }

    pub fn property(&self, name: &str) -> Option<&PropertyMeta> {
        self.properties.iter().find(|meta| meta.name == name)
    }
}

/// Registry of QML type metadata.
#[derive(Debug, Clone, Default)]
pub struct TypeRegistry {
    types: HashMap<String, TypeMetadata>,
}

impl TypeRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registry pre-populated with the built-in headless types.
    pub fn with_builtins() -> Self {
        let mut registry = Self::new();
        registry.register_builtins();
        registry
    }

    pub fn register(&mut self, metadata: TypeMetadata) {
        self.types.insert(metadata.name.clone(), metadata);
    }

    pub fn get(&self, name: &str) -> Option<&TypeMetadata> {
        self.types.get(name)
    }

    pub fn contains(&self, name: &str) -> bool {
        self.types.contains_key(name)
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.types.keys().map(String::as_str)
    }

    /// Register the minimal types required by the headless runtime.
    pub fn register_builtins(&mut self) {
        self.register(
            TypeMetadata::new("QtObject")
                .with_property("objectName", PropertyKind::String, QmlValue::String(String::new()))
                .with_default_property("data")
                .with_method("destroy", &[], "Reserved: destroy the object"),
        );

        self.register(
            TypeMetadata::new("Item")
                .with_property("x", PropertyKind::Real, QmlValue::Number(0.0))
                .with_property("y", PropertyKind::Real, QmlValue::Number(0.0))
                .with_property("width", PropertyKind::Real, QmlValue::Number(0.0))
                .with_property("height", PropertyKind::Real, QmlValue::Number(0.0))
                .with_property("z", PropertyKind::Real, QmlValue::Number(0.0))
                .with_property("opacity", PropertyKind::Real, QmlValue::Number(1.0))
                .with_property("scale", PropertyKind::Real, QmlValue::Number(1.0))
                .with_property("rotation", PropertyKind::Real, QmlValue::Number(0.0))
                .with_property("visible", PropertyKind::Bool, QmlValue::Bool(true))
                .with_property("enabled", PropertyKind::Bool, QmlValue::Bool(true))
                .with_default_property("data"),
        );

        self.register(
            TypeMetadata::new("Timer")
                .with_builtin(BuiltinKind::Timer)
                .with_property("interval", PropertyKind::Int, QmlValue::Number(1000.0))
                .with_property("repeat", PropertyKind::Bool, QmlValue::Bool(false))
                .with_property("running", PropertyKind::Bool, QmlValue::Bool(false))
                .with_property("triggeredOnStart", PropertyKind::Bool, QmlValue::Bool(false))
                .with_property("paused", PropertyKind::Bool, QmlValue::Bool(false))
                .with_signal("triggered", &[])
                .with_method("start", &[], "Start the timer")
                .with_method("stop", &[], "Stop the timer")
                .with_method("restart", &[], "Restart the timer"),
        );

        self.register(
            TypeMetadata::new("Connections")
                .with_builtin(BuiltinKind::Connections)
                .with_property("target", PropertyKind::Var, QmlValue::Undefined)
                .with_property("enabled", PropertyKind::Bool, QmlValue::Bool(true))
                .with_property(
                    "ignoreUnknownSignals",
                    PropertyKind::Bool,
                    QmlValue::Bool(false),
                ),
        );

        self.register(
            TypeMetadata::new("Binding")
                .with_builtin(BuiltinKind::Binding)
                .with_property("target", PropertyKind::Var, QmlValue::Undefined)
                .with_property("property", PropertyKind::String, QmlValue::String(String::new()))
                .with_property("value", PropertyKind::Var, QmlValue::Undefined)
                .with_property("when", PropertyKind::Bool, QmlValue::Bool(true)),
        );

        self.register(
            TypeMetadata::new("Component")
                .with_builtin(BuiltinKind::Component)
                .with_method("createObject", &["parent", "properties"], "Instantiate the template")
                .with_method("destroy", &[], "Destroy a created object"),
        );

        let make_property_animation = |name: &str| {
            TypeMetadata::new(name)
                .with_builtin(BuiltinKind::Animation)
                .with_property("target", PropertyKind::Var, QmlValue::Undefined)
                .with_property("property", PropertyKind::String, QmlValue::String(String::new()))
                .with_property("from", PropertyKind::Var, QmlValue::Undefined)
                .with_property("to", PropertyKind::Var, QmlValue::Undefined)
                .with_property("duration", PropertyKind::Int, QmlValue::Number(250.0))
                .with_property("running", PropertyKind::Bool, QmlValue::Bool(false))
                .with_property("paused", PropertyKind::Bool, QmlValue::Bool(false))
                .with_property("loops", PropertyKind::Int, QmlValue::Number(1.0))
                .with_property("alwaysRunToEnd", PropertyKind::Bool, QmlValue::Bool(false))
                .with_signal("finished", &[])
                .with_method("start", &[], "Start the animation")
                .with_method("stop", &[], "Stop the animation")
                .with_method("restart", &[], "Restart the animation")
        };
        self.register(make_property_animation("PropertyAnimation"));
        self.register(make_property_animation("NumberAnimation"));
        self.register(
            make_property_animation("RotationAnimation")
                .with_property("direction", PropertyKind::Int, QmlValue::Number(0.0)),
        );
        self.register(make_property_animation("OpacityAnimator"));
        self.register(
            make_property_animation("RotationAnimator")
                .with_property("direction", PropertyKind::Int, QmlValue::Number(0.0)),
        );
        self.register(make_property_animation("ScaleAnimator"));

        self.register(
            TypeMetadata::new("PauseAnimation")
                .with_builtin(BuiltinKind::Animation)
                .with_property("duration", PropertyKind::Int, QmlValue::Number(250.0))
                .with_property("running", PropertyKind::Bool, QmlValue::Bool(false))
                .with_property("paused", PropertyKind::Bool, QmlValue::Bool(false))
                .with_property("loops", PropertyKind::Int, QmlValue::Number(1.0))
                .with_property("alwaysRunToEnd", PropertyKind::Bool, QmlValue::Bool(false))
                .with_signal("finished", &[])
                .with_method("start", &[], "Start the animation")
                .with_method("stop", &[], "Stop the animation")
                .with_method("restart", &[], "Restart the animation"),
        );

        self.register(
            TypeMetadata::new("ScriptAction")
                .with_builtin(BuiltinKind::Animation)
                .with_property("script", PropertyKind::Var, QmlValue::Undefined)
                .with_property("running", PropertyKind::Bool, QmlValue::Bool(false))
                .with_property("paused", PropertyKind::Bool, QmlValue::Bool(false))
                .with_property("loops", PropertyKind::Int, QmlValue::Number(1.0))
                .with_property("alwaysRunToEnd", PropertyKind::Bool, QmlValue::Bool(false))
                .with_signal("finished", &[])
                .with_method("start", &[], "Start the action")
                .with_method("stop", &[], "Stop the action")
                .with_method("restart", &[], "Restart the action"),
        );

        self.register(
            TypeMetadata::new("FrameAnimation")
                .with_builtin(BuiltinKind::Animation)
                .with_property("running", PropertyKind::Bool, QmlValue::Bool(false))
                .with_property("paused", PropertyKind::Bool, QmlValue::Bool(false))
                .with_readonly_property("frameTime", PropertyKind::Real, QmlValue::Number(0.0))
                .with_readonly_property("smoothFrameTime", PropertyKind::Real, QmlValue::Number(0.0))
                .with_readonly_property("elapsedTime", PropertyKind::Real, QmlValue::Number(0.0))
                .with_signal("triggered", &[])
                .with_method("start", &[], "Start the frame animation")
                .with_method("stop", &[], "Stop the frame animation")
                .with_method("restart", &[], "Restart the frame animation"),
        );

        for name in ["Loader", "LazyLoader"] {
            let mut metadata = TypeMetadata::new(name)
                .with_builtin(BuiltinKind::Loader)
                .with_property("active", PropertyKind::Bool, QmlValue::Bool(true))
                .with_property("source", PropertyKind::String, QmlValue::String(String::new()))
                .with_property("sourceComponent", PropertyKind::Var, QmlValue::Undefined)
                .with_readonly_property("item", PropertyKind::Var, QmlValue::Null)
                .with_property("status", PropertyKind::Int, QmlValue::Number(0.0))
                .with_property("progress", PropertyKind::Real, QmlValue::Number(0.0))
                .with_property("asynchronous", PropertyKind::Bool, QmlValue::Bool(false))
                .with_signal("loaded", &[])
                .with_method("reload", &[], "Reload the source component")
                .with_method("setSource", &["source"], "Set the loader source and reload");
            if name == "LazyLoader" {
                metadata = metadata
                    .with_property("loading", PropertyKind::Bool, QmlValue::Bool(false))
                    .with_property("activeAsync", PropertyKind::Bool, QmlValue::Bool(false));
            }
            self.register(metadata);
        }

        self.register(
            TypeMetadata::new("Repeater")
                .with_builtin(BuiltinKind::Repeater)
                .with_property("model", PropertyKind::Var, QmlValue::Undefined)
                .with_property("delegate", PropertyKind::Var, QmlValue::Undefined)
                .with_readonly_property("count", PropertyKind::Int, QmlValue::Number(0.0))
                .with_method("itemAt", &["index"], "Return the delegate item at index"),
        );

        self.register(
            TypeMetadata::new("Instantiator")
                .with_builtin(BuiltinKind::Instantiator)
                .with_property("model", PropertyKind::Var, QmlValue::Undefined)
                .with_property("delegate", PropertyKind::Var, QmlValue::Undefined)
                .with_readonly_property("count", PropertyKind::Int, QmlValue::Number(0.0))
                .with_method("objectAt", &["index"], "Return the instantiated object at index"),
        );

        self.register(
            TypeMetadata::new("ListModel")
                .with_builtin(BuiltinKind::ListModel)
                .with_property("dynamicRoles", PropertyKind::Bool, QmlValue::Bool(false))
                .with_readonly_property("count", PropertyKind::Int, QmlValue::Number(0.0))
                .with_signal("countChanged", &[])
                .with_signal("dataChanged", &["index", "role"])
                .with_signal("dynamicRolesChanged", &[])
                .with_method("append", &["data"], "Append an element")
                .with_method("insert", &["index", "data"], "Insert an element")
                .with_method("remove", &["index", "count"], "Remove elements")
                .with_method("move", &["from", "to", "count"], "Move elements")
                .with_method("get", &["index"], "Return the element at index")
                .with_method("getProperty", &["index", "property"], "Return a role value")
                .with_method("set", &["index", "data"], "Replace element data")
                .with_method("setProperty", &["index", "property", "value"], "Set a role value")
                .with_method("clear", &[], "Remove all elements"),
        );

        self.register(
            TypeMetadata::new("ListElement")
                .with_builtin(BuiltinKind::ListElement),
        );

        {
            let mut list_view = TypeMetadata::new("ListView")
                .with_builtin(BuiltinKind::ListView)
                .with_default_property("data");
            for (name, kind, default) in [
                ("model", PropertyKind::Var, QmlValue::Undefined),
                ("delegate", PropertyKind::Var, QmlValue::Undefined),
                ("count", PropertyKind::Int, QmlValue::Number(0.0)),
                ("currentIndex", PropertyKind::Int, QmlValue::Number(-1.0)),
                ("currentItem", PropertyKind::Var, QmlValue::Null),
                ("currentSection", PropertyKind::String, QmlValue::String(String::new())),
                ("contentX", PropertyKind::Real, QmlValue::Number(0.0)),
                ("contentY", PropertyKind::Real, QmlValue::Number(0.0)),
                ("contentWidth", PropertyKind::Real, QmlValue::Number(0.0)),
                ("contentHeight", PropertyKind::Real, QmlValue::Number(0.0)),
                ("x", PropertyKind::Real, QmlValue::Number(0.0)),
                ("y", PropertyKind::Real, QmlValue::Number(0.0)),
                ("width", PropertyKind::Real, QmlValue::Number(0.0)),
                ("height", PropertyKind::Real, QmlValue::Number(0.0)),
                ("implicitWidth", PropertyKind::Real, QmlValue::Number(0.0)),
                ("implicitHeight", PropertyKind::Real, QmlValue::Number(0.0)),
                ("orientation", PropertyKind::Int, QmlValue::Number(0.0)),
                ("spacing", PropertyKind::Real, QmlValue::Number(0.0)),
                ("cacheBuffer", PropertyKind::Real, QmlValue::Number(0.0)),
                ("boundsBehavior", PropertyKind::Int, QmlValue::Number(0.0)),
                ("highlightMoveDuration", PropertyKind::Int, QmlValue::Number(0.0)),
                ("highlightMoveVelocity", PropertyKind::Real, QmlValue::Number(0.0)),
                ("highlightRangeMode", PropertyKind::Int, QmlValue::Number(0.0)),
                ("keyNavigationWraps", PropertyKind::Bool, QmlValue::Bool(false)),
                ("preferredHighlightBegin", PropertyKind::Real, QmlValue::Number(0.0)),
                ("preferredHighlightEnd", PropertyKind::Real, QmlValue::Number(0.0)),
                ("snapMode", PropertyKind::Int, QmlValue::Number(0.0)),
                ("highlight", PropertyKind::Var, QmlValue::Undefined),
                ("header", PropertyKind::Var, QmlValue::Undefined),
                ("footer", PropertyKind::Var, QmlValue::Undefined),
                ("headerItem", PropertyKind::Var, QmlValue::Null),
                ("footerItem", PropertyKind::Var, QmlValue::Null),
                ("reuseItems", PropertyKind::Bool, QmlValue::Bool(false)),
                ("layoutDirection", PropertyKind::Int, QmlValue::Number(0.0)),
                ("verticalLayoutDirection", PropertyKind::Int, QmlValue::Number(0.0)),
            ] {
                list_view = list_view.with_property(name, kind, default);
            }
            for signal in [
                "currentIndexChanged",
                "currentItemChanged",
                "currentSectionChanged",
                "countChanged",
                "movementStarted",
                "movementEnded",
            ] {
                list_view = list_view.with_signal(signal, &[]);
            }
            self.register(
                list_view
                    .with_method("itemAtIndex", &["index"], "Return the delegate at index")
                    .with_method("positionViewAtIndex", &["index", "mode"], "Position the view at an index")
                    .with_method("incrementCurrentIndex", &[], "Increment currentIndex")
                    .with_method("decrementCurrentIndex", &[], "Decrement currentIndex")
                    .with_method("positionViewAtBeginning", &[], "Scroll to the beginning")
                    .with_method("positionViewAtEnd", &[], "Scroll to the end"),
            );
        }

        {
            let mut grid_view = TypeMetadata::new("GridView")
                .with_builtin(BuiltinKind::GridView)
                .with_default_property("data");
            for (name, kind, default) in [
                ("model", PropertyKind::Var, QmlValue::Undefined),
                ("delegate", PropertyKind::Var, QmlValue::Undefined),
                ("count", PropertyKind::Int, QmlValue::Number(0.0)),
                ("currentIndex", PropertyKind::Int, QmlValue::Number(-1.0)),
                ("currentItem", PropertyKind::Var, QmlValue::Null),
                ("currentSection", PropertyKind::String, QmlValue::String(String::new())),
                ("contentX", PropertyKind::Real, QmlValue::Number(0.0)),
                ("contentY", PropertyKind::Real, QmlValue::Number(0.0)),
                ("contentWidth", PropertyKind::Real, QmlValue::Number(0.0)),
                ("contentHeight", PropertyKind::Real, QmlValue::Number(0.0)),
                ("x", PropertyKind::Real, QmlValue::Number(0.0)),
                ("y", PropertyKind::Real, QmlValue::Number(0.0)),
                ("width", PropertyKind::Real, QmlValue::Number(0.0)),
                ("height", PropertyKind::Real, QmlValue::Number(0.0)),
                ("implicitWidth", PropertyKind::Real, QmlValue::Number(0.0)),
                ("implicitHeight", PropertyKind::Real, QmlValue::Number(0.0)),
                ("cellWidth", PropertyKind::Real, QmlValue::Number(100.0)),
                ("cellHeight", PropertyKind::Real, QmlValue::Number(100.0)),
                ("flow", PropertyKind::Int, QmlValue::Number(0.0)),
                ("orientation", PropertyKind::Int, QmlValue::Number(0.0)),
                ("spacing", PropertyKind::Real, QmlValue::Number(0.0)),
                ("cacheBuffer", PropertyKind::Real, QmlValue::Number(0.0)),
                ("boundsBehavior", PropertyKind::Int, QmlValue::Number(0.0)),
                ("highlightMoveDuration", PropertyKind::Int, QmlValue::Number(0.0)),
                ("highlightMoveVelocity", PropertyKind::Real, QmlValue::Number(0.0)),
                ("highlightRangeMode", PropertyKind::Int, QmlValue::Number(0.0)),
                ("keyNavigationWraps", PropertyKind::Bool, QmlValue::Bool(false)),
                ("snapMode", PropertyKind::Int, QmlValue::Number(0.0)),
                ("highlight", PropertyKind::Var, QmlValue::Undefined),
                ("header", PropertyKind::Var, QmlValue::Undefined),
                ("footer", PropertyKind::Var, QmlValue::Undefined),
                ("headerItem", PropertyKind::Var, QmlValue::Null),
                ("footerItem", PropertyKind::Var, QmlValue::Null),
                ("reuseItems", PropertyKind::Bool, QmlValue::Bool(false)),
                ("layoutDirection", PropertyKind::Int, QmlValue::Number(0.0)),
            ] {
                grid_view = grid_view.with_property(name, kind, default);
            }
            for signal in [
                "currentIndexChanged",
                "currentItemChanged",
                "currentSectionChanged",
                "countChanged",
                "movementStarted",
                "movementEnded",
            ] {
                grid_view = grid_view.with_signal(signal, &[]);
            }
            self.register(
                grid_view
                    .with_method("itemAtIndex", &["index"], "Return the delegate at index")
                    .with_method("positionViewAtIndex", &["index", "mode"], "Position the view at an index")
                    .with_method("incrementCurrentIndex", &[], "Increment currentIndex")
                    .with_method("decrementCurrentIndex", &[], "Decrement currentIndex")
                    .with_method("positionViewAtBeginning", &[], "Scroll to the beginning")
                    .with_method("positionViewAtEnd", &[], "Scroll to the end"),
            );
        }

        self.register(
            TypeMetadata::new("ColorAnimation")
                .with_builtin(BuiltinKind::Animation)
                .with_property("target", PropertyKind::Var, QmlValue::Undefined)
                .with_property("property", PropertyKind::String, QmlValue::String(String::new()))
                .with_property("from", PropertyKind::Var, QmlValue::Undefined)
                .with_property("to", PropertyKind::Var, QmlValue::Undefined)
                .with_property("duration", PropertyKind::Int, QmlValue::Number(250.0))
                .with_property("running", PropertyKind::Bool, QmlValue::Bool(false))
                .with_property("paused", PropertyKind::Bool, QmlValue::Bool(false))
                .with_property("loops", PropertyKind::Int, QmlValue::Number(1.0))
                .with_property("alwaysRunToEnd", PropertyKind::Bool, QmlValue::Bool(false))
                .with_signal("finished", &[])
                .with_method("start", &[], "Start the animation")
                .with_method("stop", &[], "Stop the animation")
                .with_method("restart", &[], "Restart the animation"),
        );

        self.register(
            TypeMetadata::new("Behavior")
                .with_builtin(BuiltinKind::Behavior)
                .with_property("property", PropertyKind::String, QmlValue::String(String::new()))
                .with_property("enabled", PropertyKind::Bool, QmlValue::Bool(true)),
        );

        for name in ["SequentialAnimation", "ParallelAnimation"] {
            self.register(
                TypeMetadata::new(name)
                    .with_builtin(BuiltinKind::AnimationGroup)
                    .with_property("running", PropertyKind::Bool, QmlValue::Bool(false))
                    .with_property("paused", PropertyKind::Bool, QmlValue::Bool(false))
                    .with_property("loops", PropertyKind::Int, QmlValue::Number(1.0))
                    .with_property("target", PropertyKind::Var, QmlValue::Undefined)
                    .with_property("property", PropertyKind::String, QmlValue::String(String::new()))
                    .with_property("alwaysRunToEnd", PropertyKind::Bool, QmlValue::Bool(false))
                    .with_signal("finished", &[])
                    .with_method("start", &[], "Start the animation group")
                    .with_method("stop", &[], "Stop the animation group")
                    .with_method("restart", &[], "Restart the animation group"),
            );
        }

        for name in ["Row", "Column", "RowLayout", "ColumnLayout"] {
            self.register(
                TypeMetadata::new(name)
                    .with_builtin(BuiltinKind::Layout)
                    .with_property("x", PropertyKind::Real, QmlValue::Number(0.0))
                    .with_property("y", PropertyKind::Real, QmlValue::Number(0.0))
                    .with_property("width", PropertyKind::Real, QmlValue::Number(0.0))
                    .with_property("height", PropertyKind::Real, QmlValue::Number(0.0))
                    .with_property("spacing", PropertyKind::Real, QmlValue::Number(0.0))
                    .with_property("padding", PropertyKind::Real, QmlValue::Number(0.0)),
            );
        }

        self.register(
            TypeMetadata::new("Grid")
                .with_builtin(BuiltinKind::Layout)
                .with_property("x", PropertyKind::Real, QmlValue::Number(0.0))
                .with_property("y", PropertyKind::Real, QmlValue::Number(0.0))
                .with_property("width", PropertyKind::Real, QmlValue::Number(0.0))
                .with_property("height", PropertyKind::Real, QmlValue::Number(0.0))
                .with_property("spacing", PropertyKind::Real, QmlValue::Number(0.0))
                .with_property("columns", PropertyKind::Int, QmlValue::Number(4.0)),
        );

        self.register(
            TypeMetadata::new("section")
                .with_property("delegate", PropertyKind::Var, QmlValue::Undefined)
                .with_property("property", PropertyKind::String, QmlValue::String(String::new()))
                .with_property("criteria", PropertyKind::Int, QmlValue::Number(0.0))
                .with_property("orientation", PropertyKind::Int, QmlValue::Number(0.0)),
        );

        self.register(
            TypeMetadata::new("Anchors")
                .with_builtin(BuiltinKind::Anchors)
                .with_property("left", PropertyKind::Var, QmlValue::Bool(false))
                .with_property("right", PropertyKind::Var, QmlValue::Bool(false))
                .with_property("top", PropertyKind::Var, QmlValue::Bool(false))
                .with_property("bottom", PropertyKind::Var, QmlValue::Bool(false))
                .with_property("horizontalCenter", PropertyKind::Var, QmlValue::Undefined)
                .with_property("verticalCenter", PropertyKind::Var, QmlValue::Undefined)
                .with_property("fill", PropertyKind::Var, QmlValue::Undefined)
                .with_property("centerIn", PropertyKind::Var, QmlValue::Undefined)
                .with_property("margins", PropertyKind::Real, QmlValue::Number(0.0))
                .with_property("leftMargin", PropertyKind::Real, QmlValue::Number(0.0))
                .with_property("rightMargin", PropertyKind::Real, QmlValue::Number(0.0))
                .with_property("topMargin", PropertyKind::Real, QmlValue::Number(0.0))
                .with_property("bottomMargin", PropertyKind::Real, QmlValue::Number(0.0))
                .with_property("baseline", PropertyKind::Var, QmlValue::Undefined)
                .with_property("leftOffset", PropertyKind::Real, QmlValue::Number(0.0))
                .with_property("rightOffset", PropertyKind::Real, QmlValue::Number(0.0))
                .with_property("topOffset", PropertyKind::Real, QmlValue::Number(0.0))
                .with_property("bottomOffset", PropertyKind::Real, QmlValue::Number(0.0))
                .with_property("horizontalCenterOffset", PropertyKind::Real, QmlValue::Number(0.0))
                .with_property("verticalCenterOffset", PropertyKind::Real, QmlValue::Number(0.0))
                .with_property("baselineOffset", PropertyKind::Real, QmlValue::Number(0.0)),
        );
    }
}

/// A stored property with its current value.
#[derive(Debug, Clone)]
pub struct Property {
    pub id: PropertyId,
    pub name: String,
    pub kind: PropertyKind,
    pub value: QmlValue,
    pub default_value: QmlValue,
    pub readonly: bool,
    pub required: bool,
    pub line: Option<usize>,
}

/// A function declared on an object.
#[derive(Debug, Clone)]
pub struct FunctionDef {
    pub name: String,
    pub params: Vec<String>,
    pub body: Rc<str>,
    pub return_type: Option<String>,
    pub line: usize,
}

/// A signal declaration (`signal name(params)`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignalDef {
    pub name: String,
    pub params: Vec<String>,
}

/// A signal handler body attached to an object.
#[derive(Debug, Clone)]
pub struct Handler {
    pub owner: ObjectId,
    pub signal: Rc<str>,
    pub params: Rc<[String]>,
    pub body: Rc<str>,
    pub line: usize,
}

/// Runtime state of a QML object.
#[derive(Debug, Clone)]
pub struct QmlObject {
    pub id: ObjectId,
    pub type_name: String,
    pub builtin: BuiltinKind,
    pub parent: Option<ObjectId>,
    pub children: Vec<ObjectId>,
    pub properties: Vec<Property>,
    pub property_index: FastMap<String, u32>,
    pub dynamic_properties: FastMap<String, QmlValue>,
    pub functions: FastMap<String, FunctionDef>,
    pub signals: FastMap<String, SignalDef>,
    /// Handlers keyed by signal name (`"triggered"`, `"aChanged"`, `"completed"`).
    pub handlers: FastMap<String, Vec<Handler>>,
    pub id_name: Option<String>,
    pub scope: ScopeId,
    pub scope_object: ObjectId,
    /// Template body for `Component { ... }`.
    pub component_template: Option<Box<ObjectDecl>>,
    /// Original custom component name (file stem or inline component name)
    /// when this object is the root of a custom component instance.
    pub component_name: Option<String>,
    /// Name of the property that receives declarative child objects.
    pub default_property: Option<String>,
    pub destroyed: bool,
}

impl QmlObject {
    pub fn new(
        id: ObjectId,
        type_name: impl Into<String>,
        builtin: BuiltinKind,
        scope: ScopeId,
        scope_object: ObjectId,
    ) -> Self {
        Self {
            id,
            type_name: type_name.into(),
            builtin,
            parent: None,
            children: Vec::new(),
            properties: Vec::new(),
            property_index: FastMap::default(),
            dynamic_properties: FastMap::default(),
            functions: FastMap::default(),
            signals: FastMap::default(),
            handlers: FastMap::default(),
            id_name: None,
            scope,
            scope_object,
            component_template: None,
            component_name: None,
            default_property: None,
            destroyed: false,
        }
    }

    pub fn property(&self, name: &str) -> Option<&Property> {
        self.property_index
            .get(name)
            .and_then(|index| self.properties.get(*index as usize))
    }

    pub fn property_index(&self, name: &str) -> Option<u32> {
        self.property_index.get(name).copied()
    }

    pub fn has_property(&self, name: &str) -> bool {
        self.property_index.contains_key(name)
    }

    /// Append a property and return its stable id.
    pub fn add_property(
        &mut self,
        name: impl Into<String>,
        kind: PropertyKind,
        default: QmlValue,
        readonly: bool,
        required: bool,
        line: Option<usize>,
    ) -> PropertyId {
        let name = name.into();
        let index = self.properties.len() as u32;
        let id = PropertyId {
            object: self.id,
            index,
        };
        let coerced = default.clone().coerce(kind);
        self.properties.push(Property {
            id,
            name: name.clone(),
            kind,
            value: coerced.clone(),
            default_value: coerced,
            readonly,
            required,
            line,
        });
        self.property_index.insert(name, index);
        id
    }
}

/// Lexical scope of a component instance.
#[derive(Debug, Clone)]
pub struct ScopeData {
    pub id: ScopeId,
    pub parent: Option<ScopeId>,
    pub scope_object: ObjectId,
    pub ids: FastMap<String, ObjectId>,
    pub components: FastMap<String, ObjectDecl>,
}
