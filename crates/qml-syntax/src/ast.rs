//! Public AST for declarative QML documents.
//!
//! The shape follows the parser originally written for qmlrs (MIT, see the
//! crate README and `NOTICE`), extended with the syntax used by
//! Kani/Kabuto: list properties, inline components, pragmas, multiline enums,
//! typed function signatures and comment pragmas.
//!
//! Bindings, handlers and function bodies are kept as raw JavaScript source.
//! They are not parsed by this crate; a JavaScript engine/compiler responsible
//! for evaluating them can parse them lazily.

/// A complete QML document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Document {
    /// Import statements in source order.
    pub imports: Vec<Import>,
    /// `pragma` statements and `//@ pragma` comment directives.
    pub pragmas: Vec<Pragma>,
    /// The root object declaration.
    pub root: ObjectDecl,
}

impl Document {
    /// Return the first pragma with the given name (case-sensitive).
    pub fn pragma(&self, name: &str) -> Option<&Pragma> {
        self.pragmas.iter().find(|pragma| pragma.name == name)
    }

    /// Whether the document declares `pragma Singleton` (or `//@ pragma Singleton`).
    pub fn is_singleton(&self) -> bool {
        self.pragma("Singleton").is_some()
    }

    /// Value of `pragma ComponentBehavior`, if present (e.g. `Some("Bound")`).
    pub fn component_behavior(&self) -> Option<&str> {
        self.pragma("ComponentBehavior")
            .and_then(|pragma| pragma.value.as_deref())
    }
}

/// An `import` declaration.
///
/// Module examples:
/// `import QtQuick 2.15`, `import Quickshell.Services.Mpris`,
/// `import QtQuick.Window as QW`.
///
/// Path examples:
/// `import "../components"`, `import "root:urlslib"`,
/// `import "lib/viz.js" as Viz`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Import {
    /// Module URI, or the unquoted path when [`Import::is_file`] is true.
    pub uri: String,
    /// Optional version string such as `"2.15"`.
    pub version: Option<String>,
    /// Optional namespace qualifier from `as Name`.
    pub qualifier: Option<String>,
    /// True for quoted directory/file imports (`import "..."`).
    pub is_file: bool,
    /// 1-based source line.
    pub line: usize,
}

impl Import {
    /// Historical qmlrs helper: `"file"` for path imports, the module URI otherwise.
    pub fn module_name(&self) -> &str {
        if self.is_file {
            "file"
        } else {
            self.uri.as_str()
        }
    }

    /// The imported path when this is a quoted path import.
    pub fn path(&self) -> Option<&str> {
        self.is_file.then_some(self.uri.as_str())
    }
}

/// A `pragma` statement or a `//@ pragma ...` comment directive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pragma {
    /// Pragma name, e.g. `Singleton`, `ComponentBehavior`, `UseQApplication`.
    pub name: String,
    /// Optional value, e.g. `Bound` or `QT_DISABLE_HW_TEXTURES_CONVERSION = 1`.
    pub value: Option<String>,
    /// 1-based source line.
    pub line: usize,
    /// True for `//@ pragma ...` comment directives used by qtdeclarative
    /// tooling (qmlcachegen/qmllint) instead of a QML `pragma` statement.
    pub comment_directive: bool,
}

/// A QML object declaration such as `Item { ... }`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjectDecl {
    /// Declared type name, including a qualifier (`QtQuick.Controls.Button`).
    pub type_name: String,
    /// Property bindings, grouped property assignments and signal handlers.
    pub assignments: Vec<Assignment>,
    /// `property`, `readonly property`, `required property` and `default property` declarations.
    pub properties: Vec<PropertyDeclaration>,
    /// `signal` declarations.
    pub signals: Vec<SignalDeclaration>,
    /// `function` declarations.
    pub functions: Vec<FunctionDeclaration>,
    /// `enum` declarations.
    pub enums: Vec<EnumDeclaration>,
    /// Inline `component Name: BaseType { ... }` declarations.
    pub components: Vec<ComponentDeclaration>,
    /// Child object declarations.
    pub children: Vec<ObjectDecl>,
    /// 1-based source line where the object begins.
    pub line: usize,
}

impl ObjectDecl {
    /// Find an assignment or handler by exact name.
    pub fn assignment(&self, name: &str) -> Option<&Assignment> {
        self.assignments.iter().find(|item| item.name == name)
    }

    /// Find a property declaration by exact name.
    pub fn property(&self, name: &str) -> Option<&PropertyDeclaration> {
        self.properties.iter().find(|item| item.name == name)
    }

    /// Find a signal declaration by exact name.
    pub fn signal(&self, name: &str) -> Option<&SignalDeclaration> {
        self.signals.iter().find(|item| item.name == name)
    }

    /// Find a function declaration by exact name.
    pub fn function(&self, name: &str) -> Option<&FunctionDeclaration> {
        self.functions.iter().find(|item| item.name == name)
    }

    /// Find an enum declaration by exact name.
    pub fn enum_decl(&self, name: &str) -> Option<&EnumDeclaration> {
        self.enums.iter().find(|item| item.name == name)
    }

    /// Find an inline component by exact name.
    pub fn component(&self, name: &str) -> Option<&ComponentDeclaration> {
        self.components.iter().find(|item| item.name == name)
    }
}

/// A property binding or signal handler inside an object.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Assignment {
    /// Target property, grouped property (`anchors.centerIn`) or signal
    /// handler name (`onClicked`, `Component.onCompleted`).
    pub name: String,
    /// Bound value.
    pub value: ValueExpr,
    /// 1-based source line.
    pub line: usize,
}

/// The right-hand side of an assignment or property default.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ValueExpr {
    /// Raw JavaScript expression, handler block or function body source.
    Binding(String),
    /// A nested object declaration (`Item { ... }`, `Component { ... }`).
    Object(Box<ObjectDecl>),
    /// A QML array literal whose elements may be objects or bindings.
    Array(Vec<ValueExpr>),
}

/// Coarse classification of a property's declared type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PropertyKind {
    /// `var` or any unrecognised custom type.
    Var,
    /// `int`.
    Int,
    /// `real` or `double`.
    Real,
    /// `bool`.
    Bool,
    /// `string`.
    String,
    /// `color`.
    Color,
    /// `url`.
    Url,
    /// `list<T>` (or legacy `list`).
    List,
    /// `alias`.
    Alias,
    /// `point`.
    Point,
    /// `rect`.
    Rect,
    /// `size`.
    Size,
    /// `date`.
    Date,
    /// `font`.
    Font,
    /// Legacy `variant`.
    Variant,
}

impl PropertyKind {
    /// Classify a declared type name. Unknown/custom types map to [`PropertyKind::Var`].
    pub fn parse(name: &str) -> Self {
        match name {
            "int" => Self::Int,
            "real" | "double" => Self::Real,
            "bool" => Self::Bool,
            "string" => Self::String,
            "color" => Self::Color,
            "url" => Self::Url,
            "list" => Self::List,
            "alias" => Self::Alias,
            "point" => Self::Point,
            "rect" => Self::Rect,
            "size" => Self::Size,
            "date" => Self::Date,
            "font" => Self::Font,
            "variant" => Self::Variant,
            _ => Self::Var,
        }
    }
}

impl std::fmt::Display for PropertyKind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}

/// A `property` declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PropertyDeclaration {
    /// Property name.
    pub name: String,
    /// Declared type with normalized list brackets, e.g. `int`, `list<QtObject>`.
    pub type_name: String,
    /// Coarse classification of `type_name`.
    pub kind: PropertyKind,
    /// Optional default value / binding.
    pub default: Option<ValueExpr>,
    /// Declared with `readonly`.
    pub readonly: bool,
    /// Declared with `required`.
    pub required: bool,
    /// Declared with `default` (the default child/content property).
    pub is_default: bool,
    /// 1-based source line.
    pub line: usize,
}

impl PropertyDeclaration {
    /// For `list<T>` declarations, return `T` (for nested lists, the inner type).
    pub fn list_element_type(&self) -> Option<&str> {
        self.type_name
            .strip_prefix("list<")
            .and_then(|rest| rest.strip_suffix('>'))
    }
}

/// A `signal` declaration. Parameter names are listed in order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignalDeclaration {
    /// Signal name.
    pub name: String,
    /// Parameter names without type annotations.
    pub parameters: Vec<String>,
    /// 1-based source line.
    pub line: usize,
}

/// A `function` declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FunctionDeclaration {
    /// Function name.
    pub name: String,
    /// Parameter names without type annotations or defaults.
    pub parameters: Vec<String>,
    /// Optional return type from `function f(...): Type { ... }`.
    pub return_type: Option<String>,
    /// Raw JavaScript source of the function, including its braces.
    pub body: String,
    /// 1-based source line.
    pub line: usize,
}

/// An `enum` declaration, single or multiline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnumDeclaration {
    /// Enum name.
    pub name: String,
    /// Members in source order.
    pub members: Vec<EnumMember>,
    /// 1-based source line.
    pub line: usize,
}

/// One member of an [`EnumDeclaration`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EnumMember {
    /// Member name.
    pub name: String,
    /// Raw value expression after `=`, if any.
    pub value: Option<String>,
    /// 1-based source line.
    pub line: usize,
}

/// An inline component declaration: `component Name: BaseType { ... }`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComponentDeclaration {
    /// Component type name.
    pub name: String,
    /// Body object; its `type_name` is the base type after `:`.
    pub body: ObjectDecl,
    /// 1-based source line where `component` appears.
    pub line: usize,
}

impl ComponentDeclaration {
    /// Base type of the inline component.
    pub fn base_type(&self) -> &str {
        &self.body.type_name
    }
}
