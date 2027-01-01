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
    types: HashMap<String, Rc<TypeMetadata>>,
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
        self.types
            .insert(metadata.name.clone(), Rc::new(metadata));
    }

    pub fn get(&self, name: &str) -> Option<&TypeMetadata> {
        self.types.get(name).map(|metadata| metadata.as_ref())
    }

    pub(crate) fn get_rc(&self, name: &str) -> Option<Rc<TypeMetadata>> {
        self.types.get(name).map(Rc::clone)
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

        let mut item_metadata = TypeMetadata::new("Item")
            .with_property("x", PropertyKind::Real, QmlValue::Number(0.0))
            .with_property("y", PropertyKind::Real, QmlValue::Number(0.0))
            .with_property("width", PropertyKind::Real, QmlValue::Number(0.0))
            .with_property("height", PropertyKind::Real, QmlValue::Number(0.0))
            .with_property("implicitWidth", PropertyKind::Real, QmlValue::Number(0.0))
            .with_property("implicitHeight", PropertyKind::Real, QmlValue::Number(0.0))
            .with_property("z", PropertyKind::Real, QmlValue::Number(0.0))
            .with_property("opacity", PropertyKind::Real, QmlValue::Number(1.0))
            .with_property("scale", PropertyKind::Real, QmlValue::Number(1.0))
            .with_property("rotation", PropertyKind::Real, QmlValue::Number(0.0))
            .with_property("transformOrigin", PropertyKind::Int, QmlValue::Number(0.0))
            .with_property("transform", PropertyKind::List, QmlValue::Array(Vec::new()))
            .with_property("visible", PropertyKind::Bool, QmlValue::Bool(true))
            .with_property("enabled", PropertyKind::Bool, QmlValue::Bool(true))
            .with_property("clip", PropertyKind::Bool, QmlValue::Bool(false))
            .with_property("focus", PropertyKind::Bool, QmlValue::Bool(false))
            .with_property("activeFocus", PropertyKind::Bool, QmlValue::Bool(false))
            .with_property("activeFocusOnTab", PropertyKind::Bool, QmlValue::Bool(false))
            .with_property("focusScope", PropertyKind::Bool, QmlValue::Bool(false))
            .with_property("activeFocusItem", PropertyKind::Var, QmlValue::Null)
            .with_property("objectName", PropertyKind::String, QmlValue::String(String::new()))
            .with_property("states", PropertyKind::List, QmlValue::Array(Vec::new()))
            .with_property("state", PropertyKind::String, QmlValue::String(String::new()))
            .with_property("transitions", PropertyKind::List, QmlValue::Array(Vec::new()))
            .with_signal("stateChanged", &[])
            .with_signal("activeFocusChanged", &[])
            .with_signal("activeFocusItemChanged", &[])
            .with_method("forceActiveFocus", &[], "Force active focus on the item")
            .with_method("nextItemInFocusChain", &[], "Next item in the focus chain")
            .with_method("contains", &["x", "y"], "Test whether a point is inside the item")
            .with_method("mapToItem", &["item", "x", "y"], "Map a point to another item")
            .with_method("mapFromItem", &["item", "x", "y"], "Map a point from another item")
            .with_method("childAt", &["x", "y"], "Topmost child at a point")
            .with_method("grabToImage", &[], "Grab the item headlessly")
            .with_default_property("data");
        item_metadata.builtin = BuiltinKind::Generic;
        self.register(item_metadata.clone());
        self.register(
            TypeMetadata {
                name: "FocusScope".to_string(),
                ..item_metadata.clone()
            },
        );
        self.register(
            TypeMetadata {
                name: "Window".to_string(),
                ..item_metadata.clone()
            },
        );

        self.register(
            TypeMetadata::new("MouseArea")
                .with_property("x", PropertyKind::Real, QmlValue::Number(0.0))
                .with_property("y", PropertyKind::Real, QmlValue::Number(0.0))
                .with_property("width", PropertyKind::Real, QmlValue::Number(0.0))
                .with_property("height", PropertyKind::Real, QmlValue::Number(0.0))
                .with_property("implicitWidth", PropertyKind::Real, QmlValue::Number(0.0))
                .with_property("implicitHeight", PropertyKind::Real, QmlValue::Number(0.0))
                .with_property("z", PropertyKind::Real, QmlValue::Number(0.0))
                .with_property("opacity", PropertyKind::Real, QmlValue::Number(1.0))
                .with_property("scale", PropertyKind::Real, QmlValue::Number(1.0))
                .with_property("rotation", PropertyKind::Real, QmlValue::Number(0.0))
                .with_property("transformOrigin", PropertyKind::Int, QmlValue::Number(0.0))
                .with_property("transform", PropertyKind::List, QmlValue::Array(Vec::new()))
                .with_property("visible", PropertyKind::Bool, QmlValue::Bool(true))
                .with_property("enabled", PropertyKind::Bool, QmlValue::Bool(true))
                .with_property("clip", PropertyKind::Bool, QmlValue::Bool(false))
                .with_property("focus", PropertyKind::Bool, QmlValue::Bool(false))
                .with_property("activeFocus", PropertyKind::Bool, QmlValue::Bool(false))
                .with_property("activeFocusOnTab", PropertyKind::Bool, QmlValue::Bool(false))
                .with_property("focusScope", PropertyKind::Bool, QmlValue::Bool(false))
                .with_property("acceptedButtons", PropertyKind::Int, QmlValue::Number(1.0))
                .with_property("cursorShape", PropertyKind::Int, QmlValue::Number(0.0))
                .with_property("hoverEnabled", PropertyKind::Bool, QmlValue::Bool(false))
                .with_property("pressed", PropertyKind::Bool, QmlValue::Bool(false))
                .with_property("containsMouse", PropertyKind::Bool, QmlValue::Bool(false))
                .with_property("containsPress", PropertyKind::Bool, QmlValue::Bool(false))
                .with_property("pressedButtons", PropertyKind::Int, QmlValue::Number(0.0))
                .with_property("preventStealing", PropertyKind::Bool, QmlValue::Bool(false))
                .with_property("propagateComposedEvents", PropertyKind::Bool, QmlValue::Bool(false))
                .with_property("mouseX", PropertyKind::Real, QmlValue::Number(0.0))
                .with_property("mouseY", PropertyKind::Real, QmlValue::Number(0.0))
                .with_signal("pressed", &["mouse"])
                .with_signal("released", &["mouse"])
                .with_signal("clicked", &["mouse"])
                .with_signal("doubleClicked", &["mouse"])
                .with_signal("entered", &[])
                .with_signal("exited", &[])
                .with_signal("positionChanged", &["mouse"])
                .with_signal("wheel", &["wheel"])
                .with_signal("canceled", &["mouse"])
                .with_signal("pressAndHold", &["mouse"])
                .with_signal("dragStarted", &["mouse"])
                .with_signal("dragUpdated", &["mouse"])
                .with_signal("dragFinished", &["mouse"])
                .with_default_property("data"),
        );
        self.register(
            TypeMetadata::new("drag")
                .with_property("target", PropertyKind::Var, QmlValue::Null)
                .with_property("axis", PropertyKind::Int, QmlValue::Number(3.0))
                .with_property("threshold", PropertyKind::Real, QmlValue::Number(10.0))
                .with_property("minimumX", PropertyKind::Real, QmlValue::Number(f64::NEG_INFINITY))
                .with_property("maximumX", PropertyKind::Real, QmlValue::Number(f64::INFINITY))
                .with_property("minimumY", PropertyKind::Real, QmlValue::Number(f64::NEG_INFINITY))
                .with_property("maximumY", PropertyKind::Real, QmlValue::Number(f64::INFINITY))
                .with_property("active", PropertyKind::Bool, QmlValue::Bool(false))
                .with_property("filterChildren", PropertyKind::Bool, QmlValue::Bool(false))
                .with_property("smoothed", PropertyKind::Bool, QmlValue::Bool(false))
                .with_signal("activeChanged", &[]),
        );
        self.register(
            TypeMetadata::new("Shortcut")
                .with_property("sequence", PropertyKind::String, QmlValue::String(String::new()))
                .with_property("enabled", PropertyKind::Bool, QmlValue::Bool(true))
                .with_signal("activated", &[])
                .with_signal("activatedAmbiguously", &[]),
        );
        for name in ["HoverHandler", "PointHandler", "TapHandler", "DragHandler", "WheelHandler"] {
            let mut meta = TypeMetadata::new(name)
                .with_property("x", PropertyKind::Real, QmlValue::Number(0.0))
                .with_property("y", PropertyKind::Real, QmlValue::Number(0.0))
                .with_property("width", PropertyKind::Real, QmlValue::Number(0.0))
                .with_property("height", PropertyKind::Real, QmlValue::Number(0.0))
                .with_property("visible", PropertyKind::Bool, QmlValue::Bool(true))
                .with_property("enabled", PropertyKind::Bool, QmlValue::Bool(true))
                .with_property("active", PropertyKind::Bool, QmlValue::Bool(false))
                .with_property("hovered", PropertyKind::Bool, QmlValue::Bool(false))
                .with_property("pressed", PropertyKind::Bool, QmlValue::Bool(false))
                .with_property("acceptedButtons", PropertyKind::Int, QmlValue::Number(1.0))
                .with_property("acceptedModifiers", PropertyKind::Int, QmlValue::Number(0.0))
                .with_property("acceptedDevices", PropertyKind::Int, QmlValue::Number(0.0))
                .with_property("blocking", PropertyKind::Bool, QmlValue::Bool(false))
                .with_property("point", PropertyKind::Var, QmlValue::Undefined)
                .with_property("position", PropertyKind::Var, QmlValue::Undefined);
            if name == "TapHandler" {
                meta = meta
                    .with_property("gesturePolicy", PropertyKind::Int, QmlValue::Number(0.0))
                    .with_property("longPressThreshold", PropertyKind::Real, QmlValue::Number(0.5))
                    .with_property("doubleTap", PropertyKind::Bool, QmlValue::Bool(false))
                    .with_signal("tapped", &[])
                    .with_signal("doubleTapped", &[])
                    .with_signal("longPressed", &[])
                    .with_signal("pressed", &[])
                    .with_signal("canceled", &[]);
            }
            if name == "DragHandler" {
                meta = meta
                    .with_property("target", PropertyKind::Var, QmlValue::Null)
                    .with_property("dragThreshold", PropertyKind::Real, QmlValue::Number(10.0))
                    .with_property("translation", PropertyKind::Var, QmlValue::Undefined)
                    .with_property("centroid", PropertyKind::Var, QmlValue::Undefined)
                    .with_signal("dragStarted", &[])
                    .with_signal("dragUpdated", &[])
                    .with_signal("dragFinished", &[])
                    .with_signal("translationChanged", &[]);
            }
            if name == "WheelHandler" {
                meta = meta
                    .with_property("rotation", PropertyKind::Real, QmlValue::Number(0.0))
                    .with_property("targetScale", PropertyKind::Real, QmlValue::Number(1.0))
                    .with_signal("wheel", &[])
                    .with_signal("pointChanged", &[]);
            }
            if name == "HoverHandler" || name == "PointHandler" {
                meta = meta.with_signal("pointChanged", &[]);
            }
            self.register(meta);
        }

        self.register(
            TypeMetadata::new("TextInput")
                .with_property("x", PropertyKind::Real, QmlValue::Number(0.0))
                .with_property("y", PropertyKind::Real, QmlValue::Number(0.0))
                .with_property("width", PropertyKind::Real, QmlValue::Number(0.0))
                .with_property("height", PropertyKind::Real, QmlValue::Number(0.0))
                .with_property("implicitWidth", PropertyKind::Real, QmlValue::Number(0.0))
                .with_property("implicitHeight", PropertyKind::Real, QmlValue::Number(0.0))
                .with_property("z", PropertyKind::Real, QmlValue::Number(0.0))
                .with_property("opacity", PropertyKind::Real, QmlValue::Number(1.0))
                .with_property("scale", PropertyKind::Real, QmlValue::Number(1.0))
                .with_property("rotation", PropertyKind::Real, QmlValue::Number(0.0))
                .with_property("transformOrigin", PropertyKind::Int, QmlValue::Number(0.0))
                .with_property("transform", PropertyKind::List, QmlValue::Array(Vec::new()))
                .with_property("visible", PropertyKind::Bool, QmlValue::Bool(true))
                .with_property("enabled", PropertyKind::Bool, QmlValue::Bool(true))
                .with_property("clip", PropertyKind::Bool, QmlValue::Bool(false))
                .with_property("focus", PropertyKind::Bool, QmlValue::Bool(false))
                .with_property("activeFocus", PropertyKind::Bool, QmlValue::Bool(false))
                .with_property("activeFocusOnTab", PropertyKind::Bool, QmlValue::Bool(false))
                .with_property("focusScope", PropertyKind::Bool, QmlValue::Bool(false))
                .with_property("activeFocusItem", PropertyKind::Var, QmlValue::Null)
                .with_property("states", PropertyKind::List, QmlValue::Array(Vec::new()))
                .with_property("state", PropertyKind::String, QmlValue::String(String::new()))
                .with_property("transitions", PropertyKind::List, QmlValue::Array(Vec::new()))
                .with_property("text", PropertyKind::String, QmlValue::String(String::new()))
                .with_property("displayText", PropertyKind::String, QmlValue::String(String::new()))
                .with_property("cursorPosition", PropertyKind::Int, QmlValue::Number(0.0))
                .with_property("selectionStart", PropertyKind::Int, QmlValue::Number(0.0))
                .with_property("selectionEnd", PropertyKind::Int, QmlValue::Number(0.0))
                .with_property("selectedText", PropertyKind::String, QmlValue::String(String::new()))
                .with_property("echoMode", PropertyKind::Int, QmlValue::Number(0.0))
                .with_property("readOnly", PropertyKind::Bool, QmlValue::Bool(false))
                .with_property("maxLength", PropertyKind::Int, QmlValue::Number(32767.0))
                .with_property("validator", PropertyKind::Var, QmlValue::Undefined)
                .with_property("inputMask", PropertyKind::String, QmlValue::String(String::new()))
                .with_property("acceptableInput", PropertyKind::Bool, QmlValue::Bool(true))
                .with_property("passwordCharacter", PropertyKind::String, QmlValue::String(String::new()))
                .with_property("cursorVisible", PropertyKind::Bool, QmlValue::Bool(false))
                .with_property("inputMethodHints", PropertyKind::Int, QmlValue::Number(0.0))
                .with_property("color", PropertyKind::Color, QmlValue::String("black".into()))
                .with_property("selectionColor", PropertyKind::Color, QmlValue::String("#308cc6".into()))
                .with_property("selectedTextColor", PropertyKind::Color, QmlValue::String("white".into()))
                .with_property("horizontalAlignment", PropertyKind::Int, QmlValue::Number(0.0))
                .with_property("verticalAlignment", PropertyKind::Int, QmlValue::Number(0.0))
                .with_property("activeFocusOnPress", PropertyKind::Bool, QmlValue::Bool(false))
                .with_property("selectByMouse", PropertyKind::Bool, QmlValue::Bool(false))
                .with_property("font", PropertyKind::Var, QmlValue::Undefined)
                .with_property("objectName", PropertyKind::String, QmlValue::String(String::new()))
                .with_signal("textEdited", &["text"])
                .with_signal("editingFinished", &[])
                .with_signal("accepted", &[])
                .with_signal("textChanged", &[])
                .with_signal("cursorPositionChanged", &[])
                .with_signal("selectedTextChanged", &[])
                .with_signal("echoModeChanged", &[])
                .with_signal("acceptableInputChanged", &[])
                .with_signal("activeFocusChanged", &[])
                .with_signal("stateChanged", &[])
                .with_method("select", &["start", "end"], "Select a range of text")
                .with_method("selectAll", &[], "Select all text")
                .with_method("deselect", &[], "Clear the selection")
                .with_method("copy", &[], "Copy selected text")
                .with_method("cut", &[], "Cut selected text")
                .with_method("paste", &[], "Paste clipboard text")
                .with_method("insert", &["position", "text"], "Insert text at position")
                .with_method("remove", &["start", "end"], "Remove text in range")
                .with_method("positionToRectangle", &["position"], "Cursor rectangle for position")
                .with_method("forceActiveFocus", &[], "Force active focus on the item")
                .with_method("nextItemInFocusChain", &[], "Next item in the focus chain")
                .with_method("contains", &["x", "y"], "Test whether a point is inside the item")
                .with_method("mapToItem", &["item", "x", "y"], "Map a point to another item")
                .with_method("mapFromItem", &["item", "x", "y"], "Map a point from another item")
                .with_method("childAt", &["x", "y"], "Topmost child at a point")
                .with_method("grabToImage", &[], "Grab the item headlessly")
                .with_default_property("data"),
        );

        self.register(
            TypeMetadata::new("State")
                .with_property("name", PropertyKind::String, QmlValue::String(String::new()))
                .with_property("when", PropertyKind::Bool, QmlValue::Bool(false))
                .with_property("extend", PropertyKind::String, QmlValue::String(String::new()))
                .with_signal("whenChanged", &[])
                .with_signal("nameChanged", &[]),
        );
        self.register(
            TypeMetadata::new("PropertyChanges")
                .with_property("target", PropertyKind::Var, QmlValue::Undefined)
                .with_property("name", PropertyKind::String, QmlValue::String(String::new()))
                .with_property("value", PropertyKind::Var, QmlValue::Undefined)
                .with_property("restoreEntry", PropertyKind::Bool, QmlValue::Bool(true))
                .with_property("restoreEntryValues", PropertyKind::Bool, QmlValue::Bool(true))
                .with_property("explicit", PropertyKind::Bool, QmlValue::Bool(false)),
        );
        self.register(
            TypeMetadata::new("Transition")
                .with_property("from", PropertyKind::String, QmlValue::String("*".into()))
                .with_property("to", PropertyKind::String, QmlValue::String("*".into()))
                .with_property("running", PropertyKind::Bool, QmlValue::Bool(false))
                .with_property("enabled", PropertyKind::Bool, QmlValue::Bool(true))
                .with_property("animations", PropertyKind::List, QmlValue::Array(Vec::new()))
                .with_signal("runningChanged", &[])
                .with_signal("finished", &[]),
        );
        self.register(
            TypeMetadata::new("Keys")
                .with_property("enabled", PropertyKind::Bool, QmlValue::Bool(true))
                .with_property("forwardTo", PropertyKind::Var, QmlValue::Undefined)
                .with_property("priority", PropertyKind::Int, QmlValue::Number(1.0))
                .with_signal("pressed", &["event"])
                .with_signal("released", &["event"])
                .with_signal("returnPressed", &["event"])
                .with_signal("enterPressed", &["event"])
                .with_signal("spacePressed", &["event"])
                .with_signal("escapePressed", &["event"])
                .with_signal("tabPressed", &["event"])
                .with_signal("backtabPressed", &["event"])
                .with_signal("leftPressed", &["event"])
                .with_signal("rightPressed", &["event"])
                .with_signal("upPressed", &["event"])
                .with_signal("downPressed", &["event"])
                .with_signal("digitPressed", &["event"])
                .with_signal("asteriskPressed", &["event"]),
        );
        let mut layout_meta = TypeMetadata::new("Layout");
        for (name, kind, default) in [
            ("fillWidth", PropertyKind::Bool, QmlValue::Bool(false)),
            ("fillHeight", PropertyKind::Bool, QmlValue::Bool(false)),
            ("preferredWidth", PropertyKind::Real, QmlValue::Number(-1.0)),
            ("preferredHeight", PropertyKind::Real, QmlValue::Number(-1.0)),
            ("minimumWidth", PropertyKind::Real, QmlValue::Number(0.0)),
            ("minimumHeight", PropertyKind::Real, QmlValue::Number(0.0)),
            ("maximumWidth", PropertyKind::Real, QmlValue::Number(f64::INFINITY)),
            ("maximumHeight", PropertyKind::Real, QmlValue::Number(f64::INFINITY)),
            ("alignment", PropertyKind::Int, QmlValue::Number(0.0)),
            ("topMargin", PropertyKind::Real, QmlValue::Number(0.0)),
            ("bottomMargin", PropertyKind::Real, QmlValue::Number(0.0)),
            ("leftMargin", PropertyKind::Real, QmlValue::Number(0.0)),
            ("rightMargin", PropertyKind::Real, QmlValue::Number(0.0)),
            ("margins", PropertyKind::Real, QmlValue::Number(0.0)),
            ("preferredSize", PropertyKind::Var, QmlValue::Undefined),
            ("minimumSize", PropertyKind::Var, QmlValue::Undefined),
            ("maximumSize", PropertyKind::Var, QmlValue::Undefined),
            ("row", PropertyKind::Int, QmlValue::Number(-1.0)),
            ("column", PropertyKind::Int, QmlValue::Number(-1.0)),
        ] {
            layout_meta = layout_meta.with_property(name, kind, default);
        }
        self.register(layout_meta);
        self.register(
            TypeMetadata::new("KeyEvent")
                .with_property("key", PropertyKind::Int, QmlValue::Number(0.0))
                .with_property("text", PropertyKind::String, QmlValue::String(String::new()))
                .with_property("modifiers", PropertyKind::Int, QmlValue::Number(0.0))
                .with_property("accepted", PropertyKind::Bool, QmlValue::Bool(false))
                .with_property("isAutoRepeat", PropertyKind::Bool, QmlValue::Bool(false))
                .with_property("nativeScanCode", PropertyKind::Int, QmlValue::Number(0.0)),
        );
        self.register(
            TypeMetadata::new("ItemGrabResult")
                .with_readonly_property("url", PropertyKind::String, QmlValue::String(String::new()))
                .with_readonly_property("image", PropertyKind::Var, QmlValue::Undefined)
                .with_readonly_property("ready", PropertyKind::Bool, QmlValue::Bool(true))
                .with_readonly_property("width", PropertyKind::Real, QmlValue::Number(0.0))
                .with_readonly_property("height", PropertyKind::Real, QmlValue::Number(0.0))
                .with_signal("ready", &[])
                .with_method("saveToFile", &["filename"], "Save the grabbed image"),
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
                .with_property("properties", PropertyKind::String, QmlValue::String(String::new()))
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
                .with_property("properties", PropertyKind::String, QmlValue::String(String::new()))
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
    /// Lazily materialized default (declared) value. `None` means "same as
    /// `value` at creation"; only the two loader sites that explicitly set a
    /// distinct default (or override it later) populate this, avoiding a
    /// second full `QmlValue` (152 B) per property slot.
    pub default_value: Option<Rc<QmlValue>>,
    pub readonly: bool,
    pub required: bool,
    pub line: Option<usize>,
}

impl Property {
    /// The declared default value: the explicitly stored one, or the
    /// current value captured at creation time.
    pub fn declared_default(&self) -> &QmlValue {
        match &self.default_value {
            Some(default) => default,
            None => &self.value,
        }
    }

    /// Record an explicit default distinct from the current value.
    pub fn set_default(&mut self, default: QmlValue) {
        self.default_value = Some(Rc::new(default));
    }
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
            default_value: None,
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
