// SPDX-License-Identifier: AGPL-3.0-only
//! Quickshell 0.3.2 API metadata contract and runtime merge.
//!
//! The generated `API_TYPES` table mirrors the checked-in conformance fixture
//! (`crates/kani-conformance/tests/fixtures/quickshell-0.3.2-api.json`,
//! schema_version 2). It is the single source for registering exported types,
//! full property metadata (type/isList/isReadonly/pointer/notify/etc.),
//! signal/method parameters, enum declarations and prototype inheritance.
//! Behavioural modules refine defaults and install hooks on top; the parity
//! hook reasserts this contract after all type registrations have run.

use std::collections::HashSet;

use qml_runtime::{Engine, MethodMeta, PropertyMeta, QmlValue, SignalMeta, TypeMetadata};
use qml_syntax::PropertyKind;

#[derive(Debug, Clone, Copy)]
pub struct ApiParamContract {
    pub name: &'static str,
    pub ty: Option<&'static str>,
    pub is_list: bool,
    pub is_pointer: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct ApiPropertyContract {
    pub name: &'static str,
    pub ty: Option<&'static str>,
    pub is_list: bool,
    pub is_readonly: bool,
    pub is_pointer: bool,
    pub is_constant: bool,
    pub is_alias: bool,
    pub is_default: bool,
    pub notify: Option<&'static str>,
    pub read: Option<&'static str>,
    pub write: Option<&'static str>,
    pub reset: Option<&'static str>,
    pub bindable: Option<&'static str>,
    pub default: Option<&'static str>,
}

#[derive(Debug, Clone, Copy)]
pub struct ApiSignalContract {
    pub name: &'static str,
    pub params: &'static [ApiParamContract],
}

#[derive(Debug, Clone, Copy)]
pub struct ApiMethodContract {
    pub name: &'static str,
    pub return_type: Option<&'static str>,
    pub return_is_list: bool,
    pub return_is_pointer: bool,
    pub is_constructor: bool,
    pub is_constant: bool,
    pub params: &'static [ApiParamContract],
}

#[derive(Debug, Clone, Copy)]
pub struct ApiEnumContract {
    pub name: &'static str,
    pub ty: Option<&'static str>,
    pub values: &'static [&'static str],
}

#[derive(Debug, Clone, Copy)]
pub struct ApiTypeContract {
    pub module: &'static str,
    pub name: &'static str,
    pub internal_name: &'static str,
    pub kind: &'static str,
    pub source: &'static str,
    pub prototype: Option<&'static str>,
    pub access_semantics: Option<&'static str>,
    pub creatable: bool,
    pub singleton: bool,
    pub attached_type: Option<&'static str>,
    pub parent_property: Option<&'static str>,
    pub default_property: Option<&'static str>,
    pub exports: &'static [&'static str],
    pub export_revisions: &'static [i64],
    pub interfaces: &'static [&'static str],
    pub properties: &'static [ApiPropertyContract],
    pub signals: &'static [ApiSignalContract],
    pub methods: &'static [ApiMethodContract],
    pub enums: &'static [ApiEnumContract],
}

// BEGIN GENERATED API CONTRACT (generate_quickshell_api.py)
// Regenerate from tests/fixtures/quickshell-0.3.2-api.json; do not hand edit.
pub static API_TYPES: &[ApiTypeContract] = &[
    ApiTypeContract {
        module: "Quickshell",
        name: "BoundComponent",
        internal_name: "BoundComponent",
        kind: "cpp",
        source: "quickshell-core.qmltypes",
        prototype: Some("QQuickItem"),
        access_semantics: Some("reference"),
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: Some("parent"),
        default_property: Some("data"),
        exports: &["Quickshell/BoundComponent 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "bindValues", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("bindValuesChanged"), read: Some("bindValues"), write: Some("setBindValues"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "implicitHeight", ty: Some("double"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("implicitHeightChanged"), read: Some("implicitHeight"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "implicitWidth", ty: Some("double"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("implicitWidthChanged"), read: Some("implicitWidth"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "item", ty: Some("QObject"), is_list: false, is_readonly: true, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("loaded"), read: Some("item"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "source", ty: Some("QString"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("sourceChanged"), read: Some("source"), write: Some("setSource"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "sourceComponent", ty: Some("QQmlComponent"), is_list: false, is_readonly: false, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("sourceComponentChanged"), read: Some("sourceComponent"), write: Some("setSourceComponent"), reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "bindValuesChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "loaded",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "sourceChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "sourceComponentChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "onComponentDestroyed",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onIncubationCompleted",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onIncubationFailed",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "updateImplicitSize",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "updateSize",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell",
        name: "ColorQuantizer",
        internal_name: "ColorQuantizer",
        kind: "cpp",
        source: "quickshell-core.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell/ColorQuantizer 0.0"],
        export_revisions: &[0],
        interfaces: &["QQmlParserStatus"],
        properties: &[
            ApiPropertyContract { name: "colors", ty: Some("QColor"), is_list: true, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("colorsChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableColors"), default: None },
            ApiPropertyContract { name: "depth", ty: Some("double"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("depthChanged"), read: Some("depth"), write: Some("setDepth"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "imageRect", ty: Some("QRect"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("imageRectChanged"), read: Some("imageRect"), write: Some("setImageRect"), reset: Some("resetImageRect"), bindable: None, default: None },
            ApiPropertyContract { name: "rescaleSize", ty: Some("double"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("rescaleSizeChanged"), read: Some("rescaleSize"), write: Some("setRescaleSize"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "source", ty: Some("QUrl"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("sourceChanged"), read: Some("source"), write: Some("setSource"), reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "colorsChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "depthChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "imageRectChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "rescaleSizeChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "sourceChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "operationFinished",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "result", ty: Some("QColor"), is_list: true, is_pointer: false },
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell",
        name: "DesktopAction",
        internal_name: "DesktopAction",
        kind: "cpp",
        source: "quickshell-core.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell/DesktopAction 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "command", ty: Some("QString"), is_list: true, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("commandChanged"), read: Some("default"), write: Some("default"), reset: None, bindable: Some("bindableCommand"), default: None },
            ApiPropertyContract { name: "execString", ty: Some("QString"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("execStringChanged"), read: Some("default"), write: Some("default"), reset: None, bindable: Some("bindableExecString"), default: None },
            ApiPropertyContract { name: "icon", ty: Some("QString"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("iconChanged"), read: Some("default"), write: Some("default"), reset: None, bindable: Some("bindableIcon"), default: None },
            ApiPropertyContract { name: "id", ty: Some("QString"), is_list: false, is_readonly: false, is_pointer: false, is_constant: true, is_alias: false, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "name", ty: Some("QString"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("nameChanged"), read: Some("default"), write: Some("default"), reset: None, bindable: Some("bindableName"), default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "commandChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "execStringChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "iconChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "nameChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "execute",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: true,
                params: &[
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell",
        name: "DesktopEntries",
        internal_name: "DesktopEntries",
        kind: "cpp",
        source: "quickshell-core.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: true,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell/DesktopEntries 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "applications", ty: Some("UntypedObjectModel"), is_list: false, is_readonly: true, is_pointer: true, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("applications"), write: None, reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "applicationsChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "byId",
                return_type: Some("DesktopEntry"),
                return_is_list: false,
                return_is_pointer: true,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "id", ty: Some("QString"), is_list: false, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "heuristicLookup",
                return_type: Some("DesktopEntry"),
                return_is_list: false,
                return_is_pointer: true,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "name", ty: Some("QString"), is_list: false, is_pointer: false },
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell",
        name: "DesktopEntry",
        internal_name: "DesktopEntry",
        kind: "cpp",
        source: "quickshell-core.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell/DesktopEntry 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "actions", ty: Some("QList<DesktopAction*>"), is_list: false, is_readonly: true, is_pointer: false, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("actions"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "categories", ty: Some("QString"), is_list: true, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("categoriesChanged"), read: Some("default"), write: Some("default"), reset: None, bindable: Some("bindableCategories"), default: None },
            ApiPropertyContract { name: "command", ty: Some("QString"), is_list: true, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("commandChanged"), read: Some("default"), write: Some("default"), reset: None, bindable: Some("bindableCommand"), default: None },
            ApiPropertyContract { name: "comment", ty: Some("QString"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("commentChanged"), read: Some("default"), write: Some("default"), reset: None, bindable: Some("bindableComment"), default: None },
            ApiPropertyContract { name: "execString", ty: Some("QString"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("execStringChanged"), read: Some("default"), write: Some("default"), reset: None, bindable: Some("bindableExecString"), default: None },
            ApiPropertyContract { name: "genericName", ty: Some("QString"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("genericNameChanged"), read: Some("default"), write: Some("default"), reset: None, bindable: Some("bindableGenericName"), default: None },
            ApiPropertyContract { name: "icon", ty: Some("QString"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("iconChanged"), read: Some("default"), write: Some("default"), reset: None, bindable: Some("bindableIcon"), default: None },
            ApiPropertyContract { name: "id", ty: Some("QString"), is_list: false, is_readonly: false, is_pointer: false, is_constant: true, is_alias: false, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "keywords", ty: Some("QString"), is_list: true, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("keywordsChanged"), read: Some("default"), write: Some("default"), reset: None, bindable: Some("bindableKeywords"), default: None },
            ApiPropertyContract { name: "name", ty: Some("QString"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("nameChanged"), read: Some("default"), write: Some("default"), reset: None, bindable: Some("bindableName"), default: None },
            ApiPropertyContract { name: "noDisplay", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("noDisplayChanged"), read: Some("default"), write: Some("default"), reset: None, bindable: Some("bindableNoDisplay"), default: None },
            ApiPropertyContract { name: "runInTerminal", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("runInTerminalChanged"), read: Some("default"), write: Some("default"), reset: None, bindable: Some("bindableRunInTerminal"), default: None },
            ApiPropertyContract { name: "startupClass", ty: Some("QString"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("startupClassChanged"), read: Some("default"), write: Some("default"), reset: None, bindable: Some("bindableStartupClass"), default: None },
            ApiPropertyContract { name: "workingDirectory", ty: Some("QString"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("workingDirectoryChanged"), read: Some("default"), write: Some("default"), reset: None, bindable: Some("bindableWorkingDirectory"), default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "categoriesChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "commandChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "commentChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "execStringChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "genericNameChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "iconChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "keywordsChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "nameChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "noDisplayChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "runInTerminalChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "startupClassChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "workingDirectoryChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "execute",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: true,
                params: &[
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell",
        name: "EasingCurve",
        internal_name: "EasingCurve",
        kind: "cpp",
        source: "quickshell-core.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell/EasingCurve 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "curve", ty: Some("QEasingCurve"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("curveChanged"), read: Some("curve"), write: Some("setCurve"), reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "curveChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "interpolate",
                return_type: Some("QPointF"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: true,
                params: &[
                    ApiParamContract { name: "x", ty: Some("double"), is_list: false, is_pointer: false },
                    ApiParamContract { name: "a", ty: Some("QPointF"), is_list: false, is_pointer: false },
                    ApiParamContract { name: "b", ty: Some("QPointF"), is_list: false, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "interpolate",
                return_type: Some("QRectF"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: true,
                params: &[
                    ApiParamContract { name: "x", ty: Some("double"), is_list: false, is_pointer: false },
                    ApiParamContract { name: "a", ty: Some("QRectF"), is_list: false, is_pointer: false },
                    ApiParamContract { name: "b", ty: Some("QRectF"), is_list: false, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "interpolate",
                return_type: Some("double"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: true,
                params: &[
                    ApiParamContract { name: "x", ty: Some("double"), is_list: false, is_pointer: false },
                    ApiParamContract { name: "a", ty: Some("double"), is_list: false, is_pointer: false },
                    ApiParamContract { name: "b", ty: Some("double"), is_list: false, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "valueAt",
                return_type: Some("double"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: true,
                params: &[
                    ApiParamContract { name: "x", ty: Some("double"), is_list: false, is_pointer: false },
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell",
        name: "Edges",
        internal_name: "Edges",
        kind: "cpp",
        source: "quickshell-core.qmltypes",
        prototype: None,
        access_semantics: Some("none"),
        creatable: false,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell/Edges 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
        ],
        signals: &[
        ],
        methods: &[
        ],
        enums: &[
            ApiEnumContract { name: "Enum", ty: Some("quint8"), values: &["None", "Top", "Left", "Right", "Bottom"] },
        ],
    },
    ApiTypeContract {
        module: "Quickshell",
        name: "ElapsedTimer",
        internal_name: "ElapsedTimer",
        kind: "cpp",
        source: "quickshell-core.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell/ElapsedTimer 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
        ],
        signals: &[
        ],
        methods: &[
            ApiMethodContract {
                name: "elapsed",
                return_type: Some("double"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "elapsedMs",
                return_type: Some("qlonglong"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "elapsedNs",
                return_type: Some("qlonglong"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "restart",
                return_type: Some("double"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "restartMs",
                return_type: Some("qlonglong"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "restartNs",
                return_type: Some("qlonglong"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell",
        name: "Intersection",
        internal_name: "Intersection",
        kind: "cpp",
        source: "quickshell-core.qmltypes",
        prototype: None,
        access_semantics: Some("none"),
        creatable: false,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell/Intersection 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
        ],
        signals: &[
        ],
        methods: &[
        ],
        enums: &[
            ApiEnumContract { name: "Enum", ty: Some("quint8"), values: &["Combine", "Subtract", "Intersect", "Xor"] },
        ],
    },
    ApiTypeContract {
        module: "Quickshell",
        name: "LazyLoader",
        internal_name: "LazyLoader",
        kind: "cpp",
        source: "quickshell-core.qmltypes",
        prototype: Some("Reloadable"),
        access_semantics: Some("reference"),
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: Some("component"),
        exports: &["Quickshell/LazyLoader 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "active", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("activeChanged"), read: Some("isActive"), write: Some("setActive"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "activeAsync", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("activeChanged"), read: Some("isActive"), write: Some("setActiveAsync"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "component", ty: Some("QQmlComponent"), is_list: false, is_readonly: false, is_pointer: true, is_constant: false, is_alias: false, is_default: true, notify: Some("componentChanged"), read: Some("component"), write: Some("setComponent"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "item", ty: Some("QObject"), is_list: false, is_readonly: true, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("itemChanged"), read: Some("item"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "loading", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("loadingChanged"), read: Some("isLoading"), write: Some("setLoading"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "source", ty: Some("QString"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("sourceChanged"), read: Some("source"), write: Some("setSource"), reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "activeChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "componentChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "itemChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "loadingChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "sourceChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "onComponentDestroyed",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onIncubationCompleted",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onIncubationFailed",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell",
        name: "ObjectModel",
        internal_name: "UntypedObjectModel",
        kind: "cpp",
        source: "quickshell-core.qmltypes",
        prototype: Some("QAbstractListModel"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell/ObjectModel 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "values", ty: Some("QObjectList"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("valuesChanged"), read: Some("values"), write: None, reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "objectInsertedPost",
                params: &[
                    ApiParamContract { name: "object", ty: Some("QObject"), is_list: false, is_pointer: true },
                    ApiParamContract { name: "index", ty: Some("qsizetype"), is_list: false, is_pointer: false },
                ],
            },
            ApiSignalContract {
                name: "objectInsertedPre",
                params: &[
                    ApiParamContract { name: "object", ty: Some("QObject"), is_list: false, is_pointer: true },
                    ApiParamContract { name: "index", ty: Some("qsizetype"), is_list: false, is_pointer: false },
                ],
            },
            ApiSignalContract {
                name: "objectRemovedPost",
                params: &[
                    ApiParamContract { name: "object", ty: Some("QObject"), is_list: false, is_pointer: true },
                    ApiParamContract { name: "index", ty: Some("qsizetype"), is_list: false, is_pointer: false },
                ],
            },
            ApiSignalContract {
                name: "objectRemovedPre",
                params: &[
                    ApiParamContract { name: "object", ty: Some("QObject"), is_list: false, is_pointer: true },
                    ApiParamContract { name: "index", ty: Some("qsizetype"), is_list: false, is_pointer: false },
                ],
            },
            ApiSignalContract {
                name: "valuesChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "indexOf",
                return_type: Some("qsizetype"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: true,
                params: &[
                    ApiParamContract { name: "object", ty: Some("QObject"), is_list: false, is_pointer: true },
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell",
        name: "PersistentProperties",
        internal_name: "PersistentProperties",
        kind: "cpp",
        source: "quickshell-core.qmltypes",
        prototype: Some("Reloadable"),
        access_semantics: Some("reference"),
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell/PersistentProperties 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
        ],
        signals: &[
            ApiSignalContract {
                name: "loaded",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "reloaded",
                params: &[
                ],
            },
        ],
        methods: &[
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell",
        name: "PopupAdjustment",
        internal_name: "PopupAdjustment",
        kind: "cpp",
        source: "quickshell-core.qmltypes",
        prototype: None,
        access_semantics: Some("none"),
        creatable: false,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell/PopupAdjustment 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
        ],
        signals: &[
        ],
        methods: &[
        ],
        enums: &[
            ApiEnumContract { name: "Enum", ty: Some("quint8"), values: &["None", "SlideX", "SlideY", "Slide", "FlipX", "FlipY", "Flip", "ResizeX", "ResizeY", "Resize", "All"] },
        ],
    },
    ApiTypeContract {
        module: "Quickshell",
        name: "PopupAnchor",
        internal_name: "PopupAnchor",
        kind: "cpp",
        source: "quickshell-core.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell/PopupAnchor 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "adjustment", ty: Some("PopupAdjustment::Flags"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("adjustmentChanged"), read: Some("adjustment"), write: Some("setAdjustment"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "edges", ty: Some("Edges::Flags"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("edgesChanged"), read: Some("edges"), write: Some("setEdges"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "gravity", ty: Some("Edges::Flags"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("gravityChanged"), read: Some("gravity"), write: Some("setGravity"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "item", ty: Some("QQuickItem"), is_list: false, is_readonly: false, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("itemChanged"), read: Some("item"), write: Some("setItem"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "margins", ty: Some("Margins"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("marginsChanged"), read: Some("margins"), write: Some("setMargins"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "rect", ty: Some("Box"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("rectChanged"), read: Some("rect"), write: Some("setRect"), reset: Some("resetRect"), bindable: None, default: None },
            ApiPropertyContract { name: "window", ty: Some("QObject"), is_list: false, is_readonly: false, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("windowChanged"), read: Some("window"), write: Some("setWindow"), reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "adjustmentChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "anchoring",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "backingWindowVisibilityChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "edgesChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "gravityChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "itemChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "marginsChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "rectChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "windowChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "windowRectChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "onItemDestroyed",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onItemWindowChanged",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onWindowDestroyed",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "updateAnchor",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell",
        name: "QsMenuAnchor",
        internal_name: "qs::menu::QsMenuAnchor",
        kind: "cpp",
        source: "quickshell-core.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell/QsMenuAnchor 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "anchor", ty: Some("PopupAnchor"), is_list: false, is_readonly: true, is_pointer: true, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("anchor"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "menu", ty: Some("qs::menu::QsMenuHandle"), is_list: false, is_readonly: false, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("menuChanged"), read: Some("menu"), write: Some("setMenu"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "visible", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("visibleChanged"), read: Some("isVisible"), write: None, reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "closed",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "menuChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "opened",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "visibleChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "close",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onMenuChanged",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onMenuDestroyed",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "open",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell",
        name: "QsMenuButtonType",
        internal_name: "qs::menu::QsMenuButtonType",
        kind: "cpp",
        source: "quickshell-core.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: true,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell/QsMenuButtonType 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
        ],
        signals: &[
        ],
        methods: &[
            ApiMethodContract {
                name: "toString",
                return_type: Some("QString"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "value", ty: Some("qs::menu::QsMenuButtonType::Enum"), is_list: false, is_pointer: false },
                ],
            },
        ],
        enums: &[
            ApiEnumContract { name: "Enum", ty: Some("quint8"), values: &["None", "CheckBox", "RadioButton"] },
        ],
    },
    ApiTypeContract {
        module: "Quickshell",
        name: "QsMenuEntry",
        internal_name: "qs::menu::QsMenuEntry",
        kind: "cpp",
        source: "quickshell-core.qmltypes",
        prototype: Some("qs::menu::QsMenuHandle"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell/QsMenuEntry 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "buttonType", ty: Some("qs::menu::QsMenuButtonType::Enum"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("buttonTypeChanged"), read: Some("buttonType"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "checkState", ty: Some("Qt::CheckState"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("checkStateChanged"), read: Some("checkState"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "enabled", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("enabledChanged"), read: Some("enabled"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "hasChildren", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("hasChildrenChanged"), read: Some("hasChildren"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "icon", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("iconChanged"), read: Some("icon"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "isSeparator", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("isSeparatorChanged"), read: Some("isSeparator"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "text", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("textChanged"), read: Some("text"), write: None, reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "buttonTypeChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "checkStateChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "closed",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "enabledChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "hasChildrenChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "iconChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "isSeparatorChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "opened",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "textChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "triggered",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "display",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "parentWindow", ty: Some("QObject"), is_list: false, is_pointer: true },
                    ApiParamContract { name: "relativeX", ty: Some("int"), is_list: false, is_pointer: false },
                    ApiParamContract { name: "relativeY", ty: Some("int"), is_list: false, is_pointer: false },
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell",
        name: "QsMenuHandle",
        internal_name: "qs::menu::QsMenuHandle",
        kind: "cpp",
        source: "quickshell-core.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell/QsMenuHandle 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
        ],
        signals: &[
            ApiSignalContract {
                name: "menuChanged",
                params: &[
                ],
            },
        ],
        methods: &[
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell",
        name: "QsMenuOpener",
        internal_name: "qs::menu::QsMenuOpener",
        kind: "cpp",
        source: "quickshell-core.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell/QsMenuOpener 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "children", ty: Some("UntypedObjectModel"), is_list: false, is_readonly: true, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("childrenChanged"), read: Some("children"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "menu", ty: Some("qs::menu::QsMenuHandle"), is_list: false, is_readonly: false, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("menuChanged"), read: Some("menu"), write: Some("setMenu"), reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "childrenChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "menuChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "onMenuDestroyed",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell",
        name: "Quickshell",
        internal_name: "QuickshellGlobal",
        kind: "cpp",
        source: "quickshell-core.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: true,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell/Quickshell 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "appId", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("appId"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "cacheDir", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("cacheDir"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "clipboardText", ty: Some("QString"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("clipboardTextChanged"), read: Some("clipboardText"), write: Some("setClipboardText"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "configDir", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("configDir"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "dataDir", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("dataDir"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "instanceId", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("instanceId"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "launchTime", ty: Some("QDateTime"), is_list: false, is_readonly: true, is_pointer: false, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("launchTime"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "processId", ty: Some("int"), is_list: false, is_readonly: true, is_pointer: false, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("processId"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "screens", ty: Some("QuickshellScreenInfo"), is_list: true, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("screensChanged"), read: Some("screens"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "shellDir", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("shellDir"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "shellId", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("shellId"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "shellRoot", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("shellRoot"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "stateDir", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("stateDir"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "watchFiles", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("watchFilesChanged"), read: Some("watchFiles"), write: Some("setWatchFiles"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "workingDirectory", ty: Some("QString"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("workingDirectoryChanged"), read: Some("workingDirectory"), write: Some("setWorkingDirectory"), reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "clipboardTextChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "lastWindowClosed",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "reloadCompleted",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "reloadFailed",
                params: &[
                    ApiParamContract { name: "errorString", ty: Some("QString"), is_list: false, is_pointer: false },
                ],
            },
            ApiSignalContract {
                name: "screensChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "watchFilesChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "workingDirectoryChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "cachePath",
                return_type: Some("QString"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: true,
                params: &[
                    ApiParamContract { name: "path", ty: Some("QString"), is_list: false, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "configPath",
                return_type: Some("QString"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: true,
                params: &[
                    ApiParamContract { name: "path", ty: Some("QString"), is_list: false, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "dataPath",
                return_type: Some("QString"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: true,
                params: &[
                    ApiParamContract { name: "path", ty: Some("QString"), is_list: false, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "env",
                return_type: Some("QVariant"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "variable", ty: Some("QString"), is_list: false, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "execDetached",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "command", ty: Some("QString"), is_list: true, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "execDetached",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "context", ty: Some("qs::io::process::ProcessContext"), is_list: false, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "hasQtVersion",
                return_type: Some("bool"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "major", ty: Some("int"), is_list: false, is_pointer: false },
                    ApiParamContract { name: "minor", ty: Some("int"), is_list: false, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "hasThemeIcon",
                return_type: Some("bool"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "icon", ty: Some("QString"), is_list: false, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "hasVersion",
                return_type: Some("bool"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "major", ty: Some("int"), is_list: false, is_pointer: false },
                    ApiParamContract { name: "minor", ty: Some("int"), is_list: false, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "hasVersion",
                return_type: Some("bool"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "major", ty: Some("int"), is_list: false, is_pointer: false },
                    ApiParamContract { name: "minor", ty: Some("int"), is_list: false, is_pointer: false },
                    ApiParamContract { name: "features", ty: Some("QStringList"), is_list: false, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "iconPath",
                return_type: Some("QString"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "icon", ty: Some("QString"), is_list: false, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "iconPath",
                return_type: Some("QString"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "icon", ty: Some("QString"), is_list: false, is_pointer: false },
                    ApiParamContract { name: "check", ty: Some("bool"), is_list: false, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "iconPath",
                return_type: Some("QString"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "icon", ty: Some("QString"), is_list: false, is_pointer: false },
                    ApiParamContract { name: "fallback", ty: Some("QString"), is_list: false, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "inhibitReloadPopup",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onClipboardChanged",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "mode", ty: Some("QClipboard::Mode"), is_list: false, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "reload",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "hard", ty: Some("bool"), is_list: false, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "shellPath",
                return_type: Some("QString"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: true,
                params: &[
                    ApiParamContract { name: "path", ty: Some("QString"), is_list: false, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "statePath",
                return_type: Some("QString"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: true,
                params: &[
                    ApiParamContract { name: "path", ty: Some("QString"), is_list: false, is_pointer: false },
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell",
        name: "QuickshellSettings",
        internal_name: "QuickshellSettings",
        kind: "cpp",
        source: "quickshell-core.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell/QuickshellSettings 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "watchFiles", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("watchFilesChanged"), read: Some("watchFiles"), write: Some("setWatchFiles"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "workingDirectory", ty: Some("QString"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("workingDirectoryChanged"), read: Some("workingDirectory"), write: Some("setWorkingDirectory"), reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "lastWindowClosed",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "watchFilesChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "workingDirectoryChanged",
                params: &[
                ],
            },
        ],
        methods: &[
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell",
        name: "Region",
        internal_name: "PendingRegion",
        kind: "cpp",
        source: "quickshell-core.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: Some("regions"),
        exports: &["Quickshell/Region 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "bottomLeftRadius", ty: Some("int"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("bottomLeftRadiusChanged"), read: Some("bottomLeftRadius"), write: Some("setBottomLeftRadius"), reset: Some("resetBottomLeftRadius"), bindable: None, default: None },
            ApiPropertyContract { name: "bottomRightRadius", ty: Some("int"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("bottomRightRadiusChanged"), read: Some("bottomRightRadius"), write: Some("setBottomRightRadius"), reset: Some("resetBottomRightRadius"), bindable: None, default: None },
            ApiPropertyContract { name: "height", ty: Some("int"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("heightChanged"), read: None, write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "intersection", ty: Some("Intersection::Enum"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("intersectionChanged"), read: None, write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "item", ty: Some("QQuickItem"), is_list: false, is_readonly: false, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("itemChanged"), read: None, write: Some("setItem"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "radius", ty: Some("int"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("radiusChanged"), read: Some("radius"), write: Some("setRadius"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "regions", ty: Some("PendingRegion"), is_list: true, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: true, notify: None, read: Some("regions"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "shape", ty: Some("RegionShape::Enum"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("shapeChanged"), read: None, write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "topLeftRadius", ty: Some("int"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("topLeftRadiusChanged"), read: Some("topLeftRadius"), write: Some("setTopLeftRadius"), reset: Some("resetTopLeftRadius"), bindable: None, default: None },
            ApiPropertyContract { name: "topRightRadius", ty: Some("int"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("topRightRadiusChanged"), read: Some("topRightRadius"), write: Some("setTopRightRadius"), reset: Some("resetTopRightRadius"), bindable: None, default: None },
            ApiPropertyContract { name: "width", ty: Some("int"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("widthChanged"), read: None, write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "x", ty: Some("int"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("xChanged"), read: None, write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "y", ty: Some("int"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("yChanged"), read: None, write: None, reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "bottomLeftRadiusChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "bottomRightRadiusChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "changed",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "childrenChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "heightChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "intersectionChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "itemChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "radiusChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "shapeChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "topLeftRadiusChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "topRightRadiusChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "widthChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "xChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "yChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "onChildDestroyed",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onItemDestroyed",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell",
        name: "RegionShape",
        internal_name: "RegionShape",
        kind: "cpp",
        source: "quickshell-core.qmltypes",
        prototype: None,
        access_semantics: Some("none"),
        creatable: false,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell/RegionShape 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
        ],
        signals: &[
        ],
        methods: &[
        ],
        enums: &[
            ApiEnumContract { name: "Enum", ty: Some("quint8"), values: &["Rect", "Ellipse"] },
        ],
    },
    ApiTypeContract {
        module: "Quickshell",
        name: "Reloadable",
        internal_name: "Reloadable",
        kind: "cpp",
        source: "quickshell-core.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell/Reloadable 0.0"],
        export_revisions: &[0],
        interfaces: &["QQmlParserStatus"],
        properties: &[
            ApiPropertyContract { name: "reloadableId", ty: Some("QString"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: None },
        ],
        signals: &[
        ],
        methods: &[
            ApiMethodContract {
                name: "onGenerationDestroyed",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onReloadFinished",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell",
        name: "Retainable",
        internal_name: "RetainableHook",
        kind: "cpp",
        source: "quickshell-core.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: false,
        attached_type: Some("RetainableHook"),
        parent_property: None,
        default_property: None,
        exports: &["Quickshell/Retainable 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "retained", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("retainedChanged"), read: Some("isRetained"), write: None, reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "aboutToDestroy",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "dropped",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "retainedChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "forceUnlock",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "lock",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "unlock",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell",
        name: "RetainableLock",
        internal_name: "RetainableLock",
        kind: "cpp",
        source: "quickshell-core.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell/RetainableLock 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "locked", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("lockedChanged"), read: Some("locked"), write: Some("setLocked"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "object", ty: Some("QObject"), is_list: false, is_readonly: false, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("objectChanged"), read: Some("object"), write: Some("setObject"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "retained", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("retainedChanged"), read: Some("isRetained"), write: None, reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "aboutToDestroy",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "dropped",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "lockedChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "objectChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "retainedChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "onObjectDestroyed",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell",
        name: "Scope",
        internal_name: "ReloadPropagator",
        kind: "cpp",
        source: "quickshell-core.qmltypes",
        prototype: Some("Reloadable"),
        access_semantics: Some("reference"),
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: Some("children"),
        exports: &["Quickshell/Scope 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "children", ty: Some("QObject"), is_list: true, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: true, notify: None, read: Some("data"), write: None, reset: None, bindable: None, default: None },
        ],
        signals: &[
        ],
        methods: &[
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell",
        name: "ScriptModel",
        internal_name: "ScriptModel",
        kind: "cpp",
        source: "quickshell-core.qmltypes",
        prototype: Some("QAbstractListModel"),
        access_semantics: Some("reference"),
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell/ScriptModel 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "objectProp", ty: Some("QString"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("objectPropChanged"), read: Some("objectProp"), write: Some("setObjectProp"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "values", ty: Some("QVariantList"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("valuesChanged"), read: Some("values"), write: Some("setValues"), reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "objectPropChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "valuesChanged",
                params: &[
                ],
            },
        ],
        methods: &[
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell",
        name: "ShellRoot",
        internal_name: "ShellRoot",
        kind: "cpp",
        source: "quickshell-core.qmltypes",
        prototype: Some("ReloadPropagator"),
        access_semantics: Some("reference"),
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: Some("children"),
        exports: &["Quickshell/ShellRoot 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "settings", ty: Some("QuickshellSettings"), is_list: false, is_readonly: true, is_pointer: true, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("settings"), write: None, reset: None, bindable: None, default: None },
        ],
        signals: &[
        ],
        methods: &[
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell",
        name: "ShellScreen",
        internal_name: "QuickshellScreenInfo",
        kind: "cpp",
        source: "quickshell-core.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell/ShellScreen 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "devicePixelRatio", ty: Some("double"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("physicalPixelDensityChanged"), read: Some("devicePixelRatio"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "height", ty: Some("int"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("geometryChanged"), read: Some("height"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "logicalPixelDensity", ty: Some("double"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("logicalPixelDensityChanged"), read: Some("logicalPixelDensity"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "model", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("model"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "name", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("name"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "orientation", ty: Some("Qt::ScreenOrientation"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("orientationChanged"), read: Some("orientation"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "physicalPixelDensity", ty: Some("double"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("physicalPixelDensityChanged"), read: Some("physicalPixelDensity"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "primaryOrientation", ty: Some("Qt::ScreenOrientation"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("primaryOrientationChanged"), read: Some("primaryOrientation"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "serialNumber", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("serialNumber"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "width", ty: Some("int"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("geometryChanged"), read: Some("width"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "x", ty: Some("int"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("geometryChanged"), read: Some("x"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "y", ty: Some("int"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("geometryChanged"), read: Some("y"), write: None, reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "geometryChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "logicalPixelDensityChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "orientationChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "physicalPixelDensityChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "primaryOrientationChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "screenDestroyed",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "toString",
                return_type: Some("QString"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: true,
                params: &[
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell",
        name: "Singleton",
        internal_name: "Singleton",
        kind: "cpp",
        source: "quickshell-core.qmltypes",
        prototype: Some("ReloadPropagator"),
        access_semantics: Some("reference"),
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: Some("children"),
        exports: &["Quickshell/Singleton 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
        ],
        signals: &[
        ],
        methods: &[
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell",
        name: "SystemClock",
        internal_name: "SystemClock",
        kind: "cpp",
        source: "quickshell-core.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell/SystemClock 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "date", ty: Some("QDateTime"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("dateChanged"), read: Some("date"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "enabled", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("enabledChanged"), read: Some("enabled"), write: Some("setEnabled"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "hours", ty: Some("uint"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("dateChanged"), read: Some("hours"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "minutes", ty: Some("uint"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("dateChanged"), read: Some("minutes"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "precision", ty: Some("SystemClock::Enum"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("precisionChanged"), read: Some("precision"), write: Some("setPrecision"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "seconds", ty: Some("uint"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("dateChanged"), read: Some("seconds"), write: None, reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "dateChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "enabledChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "precisionChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "onTimeout",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
        ],
        enums: &[
            ApiEnumContract { name: "Enum", ty: Some("quint8"), values: &["Hours", "Minutes", "Seconds"] },
        ],
    },
    ApiTypeContract {
        module: "Quickshell",
        name: "TransformWatcher",
        internal_name: "TransformWatcher",
        kind: "cpp",
        source: "quickshell-core.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell/TransformWatcher 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "a", ty: Some("QQuickItem"), is_list: false, is_readonly: false, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("aChanged"), read: Some("a"), write: Some("setA"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "b", ty: Some("QQuickItem"), is_list: false, is_readonly: false, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("bChanged"), read: Some("b"), write: Some("setB"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "commonParent", ty: Some("QQuickItem"), is_list: false, is_readonly: false, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("commonParentChanged"), read: Some("commonParent"), write: Some("setCommonParent"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "transform", ty: Some("QObject"), is_list: false, is_readonly: true, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("transformChanged"), read: Some("transform"), write: None, reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "aChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "bChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "commonParentChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "transformChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "aDestroyed",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "bDestroyed",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "itemDestroyed",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "recalcChains",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell",
        name: "Variants",
        internal_name: "Variants",
        kind: "cpp",
        source: "quickshell-core.qmltypes",
        prototype: Some("Reloadable"),
        access_semantics: Some("reference"),
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: Some("delegate"),
        exports: &["Quickshell/Variants 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "delegate", ty: Some("QQmlComponent"), is_list: false, is_readonly: false, is_pointer: true, is_constant: false, is_alias: false, is_default: true, notify: None, read: None, write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "instances", ty: Some("QObject"), is_list: true, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("instancesChanged"), read: Some("instances"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "model", ty: Some("QVariant"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("modelChanged"), read: Some("model"), write: Some("setModel"), reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "instancesChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "modelChanged",
                params: &[
                ],
            },
        ],
        methods: &[
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell",
        name: "box",
        internal_name: "Box",
        kind: "cpp",
        source: "quickshell-core.qmltypes",
        prototype: None,
        access_semantics: Some("value"),
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell/box 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "h", ty: Some("int"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "height", ty: Some("int"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "w", ty: Some("int"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "width", ty: Some("int"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "x", ty: Some("int"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "y", ty: Some("int"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: None },
        ],
        signals: &[
        ],
        methods: &[
            ApiMethodContract {
                name: "Box",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: true,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "rect", ty: Some("QPoint"), is_list: false, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "Box",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: true,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "rect", ty: Some("QPointF"), is_list: false, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "Box",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: true,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "rect", ty: Some("QRect"), is_list: false, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "Box",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: true,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "rect", ty: Some("QRectF"), is_list: false, is_pointer: false },
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell",
        name: "margins",
        internal_name: "Margins",
        kind: "cpp",
        source: "quickshell-core.qmltypes",
        prototype: None,
        access_semantics: Some("value"),
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell/margins 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "bottom", ty: Some("int"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "left", ty: Some("int"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "right", ty: Some("int"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "top", ty: Some("int"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: None },
        ],
        signals: &[
        ],
        methods: &[
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Bluetooth",
        name: "Bluetooth",
        internal_name: "qs::bluetooth::BluezQml",
        kind: "cpp",
        source: "Bluetooth/quickshell-bluetooth.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: true,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Bluetooth/Bluetooth 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "adapters", ty: Some("UntypedObjectModel"), is_list: false, is_readonly: true, is_pointer: true, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("adapters"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "defaultAdapter", ty: Some("BluetoothAdapter"), is_list: false, is_readonly: true, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("defaultAdapterChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableDefaultAdapter"), default: None },
            ApiPropertyContract { name: "devices", ty: Some("UntypedObjectModel"), is_list: false, is_readonly: true, is_pointer: true, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("devices"), write: None, reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "defaultAdapterChanged",
                params: &[
                ],
            },
        ],
        methods: &[
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Bluetooth",
        name: "BluetoothAdapter",
        internal_name: "qs::bluetooth::BluetoothAdapter",
        kind: "cpp",
        source: "Bluetooth/quickshell-bluetooth.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Bluetooth/BluetoothAdapter 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "adapterId", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("adapterId"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "dbusPath", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("path"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "devices", ty: Some("UntypedObjectModel"), is_list: false, is_readonly: true, is_pointer: true, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("devices"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "discoverable", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("discoverableChanged"), read: Some("discoverable"), write: Some("setDiscoverable"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "discoverableTimeout", ty: Some("uint"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("discoverableTimeoutChanged"), read: Some("discoverableTimeout"), write: Some("setDiscoverableTimeout"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "discovering", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("discoveringChanged"), read: Some("discovering"), write: Some("setDiscovering"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "enabled", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("enabledChanged"), read: Some("enabled"), write: Some("setEnabled"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "name", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("nameChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableName"), default: None },
            ApiPropertyContract { name: "pairable", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("pairableChanged"), read: Some("pairable"), write: Some("setPairable"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "pairableTimeout", ty: Some("uint"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("pairableTimeoutChanged"), read: Some("pairableTimeout"), write: Some("setPairableTimeout"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "state", ty: Some("BluetoothAdapterState::Enum"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("stateChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableState"), default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "discoverableChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "discoverableTimeoutChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "discoveringChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "enabledChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "nameChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "pairableChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "pairableTimeoutChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "stateChanged",
                params: &[
                ],
            },
        ],
        methods: &[
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Bluetooth",
        name: "BluetoothAdapterState",
        internal_name: "qs::bluetooth::BluetoothAdapterState",
        kind: "cpp",
        source: "Bluetooth/quickshell-bluetooth.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: true,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Bluetooth/BluetoothAdapterState 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
        ],
        signals: &[
        ],
        methods: &[
            ApiMethodContract {
                name: "toString",
                return_type: Some("QString"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "state", ty: Some("BluetoothAdapterState::Enum"), is_list: false, is_pointer: false },
                ],
            },
        ],
        enums: &[
            ApiEnumContract { name: "Enum", ty: Some("quint8"), values: &["Disabled", "Enabled", "Enabling", "Disabling", "Blocked"] },
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Bluetooth",
        name: "BluetoothDevice",
        internal_name: "qs::bluetooth::BluetoothDevice",
        kind: "cpp",
        source: "Bluetooth/quickshell-bluetooth.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Bluetooth/BluetoothDevice 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "adapter", ty: Some("BluetoothAdapter"), is_list: false, is_readonly: true, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("adapterChanged"), read: Some("adapter"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "address", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("addressChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableAddress"), default: None },
            ApiPropertyContract { name: "battery", ty: Some("double"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("batteryChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableBattery"), default: None },
            ApiPropertyContract { name: "batteryAvailable", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("batteryAvailableChanged"), read: Some("batteryAvailable"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "blocked", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("blockedChanged"), read: Some("blocked"), write: Some("setBlocked"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "bonded", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("bondedChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableBonded"), default: None },
            ApiPropertyContract { name: "connected", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("connectedChanged"), read: Some("connected"), write: Some("setConnected"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "dbusPath", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("path"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "deviceName", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("deviceNameChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableDeviceName"), default: None },
            ApiPropertyContract { name: "icon", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("iconChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableIcon"), default: None },
            ApiPropertyContract { name: "name", ty: Some("QString"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("nameChanged"), read: Some("name"), write: Some("setName"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "paired", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("pairedChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindablePaired"), default: None },
            ApiPropertyContract { name: "pairing", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("pairingChanged"), read: Some("pairing"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "state", ty: Some("BluetoothDeviceState::Enum"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("stateChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableState"), default: None },
            ApiPropertyContract { name: "trusted", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("trustedChanged"), read: Some("trusted"), write: Some("setTrusted"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "wakeAllowed", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("wakeAllowedChanged"), read: Some("wakeAllowed"), write: Some("setWakeAllowed"), reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "adapterChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "addressChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "batteryAvailableChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "batteryChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "blockedChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "bondedChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "connectedChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "deviceNameChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "iconChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "nameChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "pairedChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "pairingChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "stateChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "trustedChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "wakeAllowedChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "cancelPair",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "connect",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "disconnect",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "forget",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "pair",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Bluetooth",
        name: "BluetoothDeviceState",
        internal_name: "qs::bluetooth::BluetoothDeviceState",
        kind: "cpp",
        source: "Bluetooth/quickshell-bluetooth.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: true,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Bluetooth/BluetoothDeviceState 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
        ],
        signals: &[
        ],
        methods: &[
            ApiMethodContract {
                name: "toString",
                return_type: Some("QString"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "state", ty: Some("BluetoothDeviceState::Enum"), is_list: false, is_pointer: false },
                ],
            },
        ],
        enums: &[
            ApiEnumContract { name: "Enum", ty: Some("quint8"), values: &["Disconnected", "Connected", "Disconnecting", "Connecting"] },
        ],
    },
    ApiTypeContract {
        module: "Quickshell.DBusMenu",
        name: "DBusMenuHandle",
        internal_name: "qs::dbus::dbusmenu::DBusMenu",
        kind: "cpp",
        source: "DBusMenu/quickshell-dbusmenu.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.DBusMenu/DBusMenuHandle 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "menu", ty: Some("qs::dbus::dbusmenu::DBusMenuItem"), is_list: false, is_readonly: true, is_pointer: true, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("menu"), write: None, reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "iconThemePathChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "onItemPropertiesUpdated",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "updatedProps", ty: Some("DBusMenuItemPropertiesList"), is_list: false, is_pointer: false },
                    ApiParamContract { name: "removedProps", ty: Some("DBusMenuItemPropertyNamesList"), is_list: false, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "onLayoutUpdated",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "revision", ty: Some("uint"), is_list: false, is_pointer: false },
                    ApiParamContract { name: "parent", ty: Some("int"), is_list: false, is_pointer: false },
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.DBusMenu",
        name: "DBusMenuItem",
        internal_name: "qs::dbus::dbusmenu::DBusMenuItem",
        kind: "cpp",
        source: "DBusMenu/quickshell-dbusmenu.qmltypes",
        prototype: Some("QsMenuEntry"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.DBusMenu/DBusMenuItem 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "menuHandle", ty: Some("qs::dbus::dbusmenu::DBusMenu"), is_list: false, is_readonly: true, is_pointer: true, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("menuHandle"), write: None, reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "layoutUpdated",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "sendClosed",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: true,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "sendOpened",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: true,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "sendTriggered",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: true,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "updateLayout",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: true,
                params: &[
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Hyprland._FocusGrab",
        name: "HyprlandFocusGrab",
        internal_name: "qs::hyprland::HyprlandFocusGrab",
        kind: "cpp",
        source: "Hyprland/_FocusGrab/quickshell-hyprland-focus-grab.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Hyprland._FocusGrab/HyprlandFocusGrab 0.0"],
        export_revisions: &[0],
        interfaces: &["QQmlParserStatus"],
        properties: &[
            ApiPropertyContract { name: "active", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("activeChanged"), read: Some("isActive"), write: Some("setActive"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "windows", ty: Some("QObjectList"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("windowsChanged"), read: Some("windows"), write: Some("setWindows"), reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "activeChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "cleared",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "windowsChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "onGrabActivated",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onGrabCleared",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onObjectDestroyed",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "object", ty: Some("QObject"), is_list: false, is_pointer: true },
                ],
            },
            ApiMethodContract {
                name: "onProxyConnected",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Hyprland._GlobalShortcuts",
        name: "GlobalShortcut",
        internal_name: "qs::hyprland::global_shortcuts::GlobalShortcut",
        kind: "cpp",
        source: "Hyprland/_GlobalShortcuts/quickshell-hyprland-global-shortcuts.qmltypes",
        prototype: Some("PostReloadHook"),
        access_semantics: Some("reference"),
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Hyprland._GlobalShortcuts/GlobalShortcut 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "appid", ty: Some("QString"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("appidChanged"), read: Some("appid"), write: Some("setAppid"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "description", ty: Some("QString"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("descriptionChanged"), read: Some("description"), write: Some("setDescription"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "name", ty: Some("QString"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("nameChanged"), read: Some("name"), write: Some("setName"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "pressed", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("pressedChanged"), read: Some("isPressed"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "triggerDescription", ty: Some("QString"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("triggerDescriptionChanged"), read: Some("triggerDescription"), write: Some("setTriggerDescription"), reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "appidChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "descriptionChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "nameChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "pressed",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "pressedChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "released",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "triggerDescriptionChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "onPressed",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onReleased",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Hyprland._Ipc",
        name: "Hyprland",
        internal_name: "qs::hyprland::ipc::HyprlandIpcQml",
        kind: "cpp",
        source: "Hyprland/_Ipc/quickshell-hyprland-ipc.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: true,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Hyprland._Ipc/Hyprland 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "activeToplevel", ty: Some("qs::hyprland::ipc::HyprlandToplevel"), is_list: false, is_readonly: true, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("activeToplevelChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableActiveToplevel"), default: None },
            ApiPropertyContract { name: "eventSocketPath", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("eventSocketPath"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "focusedMonitor", ty: Some("qs::hyprland::ipc::HyprlandMonitor"), is_list: false, is_readonly: true, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("focusedMonitorChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableFocusedMonitor"), default: None },
            ApiPropertyContract { name: "focusedWorkspace", ty: Some("qs::hyprland::ipc::HyprlandWorkspace"), is_list: false, is_readonly: true, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("focusedWorkspaceChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableFocusedWorkspace"), default: None },
            ApiPropertyContract { name: "monitors", ty: Some("UntypedObjectModel"), is_list: false, is_readonly: true, is_pointer: true, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("monitors"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "requestSocketPath", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("requestSocketPath"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "toplevels", ty: Some("UntypedObjectModel"), is_list: false, is_readonly: true, is_pointer: true, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("toplevels"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "usingLua", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("usingLuaChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableUsingLua"), default: None },
            ApiPropertyContract { name: "workspaces", ty: Some("UntypedObjectModel"), is_list: false, is_readonly: true, is_pointer: true, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("workspaces"), write: None, reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "activeToplevelChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "focusedMonitorChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "focusedWorkspaceChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "rawEvent",
                params: &[
                    ApiParamContract { name: "event", ty: Some("qs::hyprland::ipc::HyprlandIpcEvent"), is_list: false, is_pointer: true },
                ],
            },
            ApiSignalContract {
                name: "usingLuaChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "dispatch",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "request", ty: Some("QString"), is_list: false, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "monitorFor",
                return_type: Some("HyprlandMonitor"),
                return_is_list: false,
                return_is_pointer: true,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "screen", ty: Some("QuickshellScreenInfo"), is_list: false, is_pointer: true },
                ],
            },
            ApiMethodContract {
                name: "refreshMonitors",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "refreshToplevels",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "refreshWorkspaces",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Hyprland._Ipc",
        name: "HyprlandEvent",
        internal_name: "qs::hyprland::ipc::HyprlandIpcEvent",
        kind: "cpp",
        source: "Hyprland/_Ipc/quickshell-hyprland-ipc.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Hyprland._Ipc/HyprlandEvent 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "data", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("dataStr"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "name", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("nameStr"), write: None, reset: None, bindable: None, default: None },
        ],
        signals: &[
        ],
        methods: &[
            ApiMethodContract {
                name: "parse",
                return_type: Some("QString"),
                return_is_list: true,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: true,
                params: &[
                    ApiParamContract { name: "argumentCount", ty: Some("int"), is_list: false, is_pointer: false },
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Hyprland._Ipc",
        name: "HyprlandMonitor",
        internal_name: "qs::hyprland::ipc::HyprlandMonitor",
        kind: "cpp",
        source: "Hyprland/_Ipc/quickshell-hyprland-ipc.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Hyprland._Ipc/HyprlandMonitor 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "activeWorkspace", ty: Some("qs::hyprland::ipc::HyprlandWorkspace"), is_list: false, is_readonly: true, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("activeWorkspaceChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableActiveWorkspace"), default: None },
            ApiPropertyContract { name: "description", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("descriptionChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableDescription"), default: None },
            ApiPropertyContract { name: "focused", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("focusedChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableFocused"), default: None },
            ApiPropertyContract { name: "height", ty: Some("int"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("heightChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableHeight"), default: None },
            ApiPropertyContract { name: "id", ty: Some("int"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("idChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableId"), default: None },
            ApiPropertyContract { name: "lastIpcObject", ty: Some("QVariantMap"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("lastIpcObjectChanged"), read: Some("lastIpcObject"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "name", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("nameChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableName"), default: None },
            ApiPropertyContract { name: "scale", ty: Some("double"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("scaleChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableScale"), default: None },
            ApiPropertyContract { name: "width", ty: Some("int"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("widthChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableWidth"), default: None },
            ApiPropertyContract { name: "x", ty: Some("int"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("xChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableX"), default: None },
            ApiPropertyContract { name: "y", ty: Some("int"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("yChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableY"), default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "activeWorkspaceChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "descriptionChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "focusedChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "heightChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "idChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "lastIpcObjectChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "nameChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "scaleChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "widthChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "xChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "yChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "onActiveWorkspaceDestroyed",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Hyprland._Ipc",
        name: "HyprlandToplevel",
        internal_name: "qs::hyprland::ipc::HyprlandToplevel",
        kind: "cpp",
        source: "Hyprland/_Ipc/quickshell-hyprland-ipc.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: false,
        attached_type: Some("qs::hyprland::ipc::HyprlandToplevel"),
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Hyprland._Ipc/HyprlandToplevel 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "activated", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("activatedChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableActivated"), default: None },
            ApiPropertyContract { name: "address", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("addressChanged"), read: Some("addressStr"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "handle", ty: Some("HyprlandToplevel"), is_list: false, is_readonly: true, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("hyprlandHandleChanged"), read: Some("hyprlandHandle"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "lastIpcObject", ty: Some("QVariantMap"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("lastIpcObjectChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableLastIpcObject"), default: None },
            ApiPropertyContract { name: "monitor", ty: Some("qs::hyprland::ipc::HyprlandMonitor"), is_list: false, is_readonly: true, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("monitorChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableMonitor"), default: None },
            ApiPropertyContract { name: "title", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("titleChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableTitle"), default: None },
            ApiPropertyContract { name: "urgent", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("urgentChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableUrgent"), default: None },
            ApiPropertyContract { name: "wayland", ty: Some("qs::wayland::toplevel_management::Toplevel"), is_list: false, is_readonly: true, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("waylandHandleChanged"), read: Some("waylandHandle"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "workspace", ty: Some("qs::hyprland::ipc::HyprlandWorkspace"), is_list: false, is_readonly: true, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("workspaceChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableWorkspace"), default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "activatedChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "addressChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "hyprlandHandleChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "lastIpcObjectChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "monitorChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "titleChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "urgentChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "waylandHandleChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "workspaceChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "onActivatedChanged",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Hyprland._Ipc",
        name: "HyprlandWorkspace",
        internal_name: "qs::hyprland::ipc::HyprlandWorkspace",
        kind: "cpp",
        source: "Hyprland/_Ipc/quickshell-hyprland-ipc.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Hyprland._Ipc/HyprlandWorkspace 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "active", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("activeChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableActive"), default: None },
            ApiPropertyContract { name: "focused", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("focusedChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableFocused"), default: None },
            ApiPropertyContract { name: "hasFullscreen", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("hasFullscreenChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableHasFullscreen"), default: None },
            ApiPropertyContract { name: "id", ty: Some("int"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("idChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableId"), default: None },
            ApiPropertyContract { name: "lastIpcObject", ty: Some("QVariantMap"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("lastIpcObjectChanged"), read: Some("lastIpcObject"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "monitor", ty: Some("qs::hyprland::ipc::HyprlandMonitor"), is_list: false, is_readonly: true, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("monitorChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableMonitor"), default: None },
            ApiPropertyContract { name: "name", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("nameChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableName"), default: None },
            ApiPropertyContract { name: "toplevels", ty: Some("UntypedObjectModel"), is_list: false, is_readonly: true, is_pointer: true, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("toplevels"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "urgent", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("urgentChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableUrgent"), default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "activeChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "focusedChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "hasFullscreenChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "idChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "lastIpcObjectChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "monitorChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "nameChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "urgentChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "activate",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onMonitorDestroyed",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "updateUrgent",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Hyprland._SurfaceExtensions",
        name: "HyprlandWindow",
        internal_name: "qs::hyprland::surface::HyprlandWindow",
        kind: "cpp",
        source: "Hyprland/_SurfaceExtensions/quickshell-hyprland-surface-extensions.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: false,
        attached_type: Some("qs::hyprland::surface::HyprlandWindow"),
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Hyprland._SurfaceExtensions/HyprlandWindow 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "opacity", ty: Some("double"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("opacityChanged"), read: Some("opacity"), write: Some("setOpacity"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "visibleMask", ty: Some("PendingRegion"), is_list: false, is_readonly: false, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("visibleMaskChanged"), read: Some("visibleMask"), write: Some("setVisibleMask"), reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "opacityChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "visibleMaskChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "onProxyWindowDestroyed",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onVisibleMaskDestroyed",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onWaylandSurfaceCreated",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onWaylandSurfaceDestroyed",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onWaylandWindowDestroyed",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onWindowConnected",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onWindowPolished",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onWindowVisibleChanged",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "updateVisibleMask",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.I3._Ipc",
        name: "I3",
        internal_name: "qs::i3::ipc::I3IpcQml",
        kind: "cpp",
        source: "I3/_Ipc/quickshell-i3-ipc.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: true,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.I3._Ipc/I3 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "focusedMonitor", ty: Some("qs::i3::ipc::I3Monitor"), is_list: false, is_readonly: true, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("focusedMonitorChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableFocusedMonitor"), default: None },
            ApiPropertyContract { name: "focusedWorkspace", ty: Some("qs::i3::ipc::I3Workspace"), is_list: false, is_readonly: true, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("focusedWorkspaceChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableFocusedWorkspace"), default: None },
            ApiPropertyContract { name: "monitors", ty: Some("UntypedObjectModel"), is_list: false, is_readonly: true, is_pointer: true, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("monitors"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "socketPath", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("socketPath"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "workspaces", ty: Some("UntypedObjectModel"), is_list: false, is_readonly: true, is_pointer: true, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("workspaces"), write: None, reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "connected",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "focusedMonitorChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "focusedWorkspaceChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "rawEvent",
                params: &[
                    ApiParamContract { name: "event", ty: Some("I3IpcEvent"), is_list: false, is_pointer: true },
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "dispatch",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "request", ty: Some("QString"), is_list: false, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "findMonitorByName",
                return_type: Some("I3Monitor"),
                return_is_list: false,
                return_is_pointer: true,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "name", ty: Some("QString"), is_list: false, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "findWorkspaceByName",
                return_type: Some("I3Workspace"),
                return_is_list: false,
                return_is_pointer: true,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "name", ty: Some("QString"), is_list: false, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "monitorFor",
                return_type: Some("I3Monitor"),
                return_is_list: false,
                return_is_pointer: true,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "screen", ty: Some("QuickshellScreenInfo"), is_list: false, is_pointer: true },
                ],
            },
            ApiMethodContract {
                name: "refreshMonitors",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "refreshWorkspaces",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.I3._Ipc",
        name: "I3Event",
        internal_name: "qs::i3::ipc::I3IpcEvent",
        kind: "cpp",
        source: "I3/_Ipc/quickshell-i3-ipc.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.I3._Ipc/I3Event 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "data", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("data"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "type", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("type"), write: None, reset: None, bindable: None, default: None },
        ],
        signals: &[
        ],
        methods: &[
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.I3._Ipc",
        name: "I3IpcListener",
        internal_name: "qs::i3::ipc::I3IpcListener",
        kind: "cpp",
        source: "I3/_Ipc/quickshell-i3-ipc.qmltypes",
        prototype: Some("PostReloadHook"),
        access_semantics: Some("reference"),
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.I3._Ipc/I3IpcListener 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "subscriptions", ty: Some("QString"), is_list: true, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("subscriptionsChanged"), read: Some("subscriptions"), write: Some("setSubscriptions"), reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "ipcEvent",
                params: &[
                    ApiParamContract { name: "event", ty: Some("I3IpcEvent"), is_list: false, is_pointer: true },
                ],
            },
            ApiSignalContract {
                name: "subscriptionsChanged",
                params: &[
                ],
            },
        ],
        methods: &[
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.I3._Ipc",
        name: "I3Monitor",
        internal_name: "qs::i3::ipc::I3Monitor",
        kind: "cpp",
        source: "I3/_Ipc/quickshell-i3-ipc.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.I3._Ipc/I3Monitor 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "activeWorkspace", ty: Some("qs::i3::ipc::I3Workspace"), is_list: false, is_readonly: true, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("activeWorkspaceChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableActiveWorkspace"), default: None },
            ApiPropertyContract { name: "focused", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("focusedChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableFocused"), default: None },
            ApiPropertyContract { name: "focusedWorkspace", ty: Some("qs::i3::ipc::I3Workspace"), is_list: false, is_readonly: true, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("activeWorkspaceChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableActiveWorkspace"), default: None },
            ApiPropertyContract { name: "height", ty: Some("int"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("heightChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableHeight"), default: None },
            ApiPropertyContract { name: "id", ty: Some("int"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("idChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableId"), default: None },
            ApiPropertyContract { name: "lastIpcObject", ty: Some("QVariantMap"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("lastIpcObjectChanged"), read: Some("lastIpcObject"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "name", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("nameChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableName"), default: None },
            ApiPropertyContract { name: "power", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("powerChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindablePower"), default: None },
            ApiPropertyContract { name: "scale", ty: Some("double"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("scaleChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableScale"), default: None },
            ApiPropertyContract { name: "width", ty: Some("int"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("widthChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableWidth"), default: None },
            ApiPropertyContract { name: "x", ty: Some("int"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("xChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableX"), default: None },
            ApiPropertyContract { name: "y", ty: Some("int"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("yChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableY"), default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "activeWorkspaceChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "focusedChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "heightChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "idChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "lastIpcObjectChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "nameChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "powerChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "scaleChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "widthChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "xChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "yChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "onActiveWorkspaceDestroyed",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.I3._Ipc",
        name: "I3Workspace",
        internal_name: "qs::i3::ipc::I3Workspace",
        kind: "cpp",
        source: "I3/_Ipc/quickshell-i3-ipc.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.I3._Ipc/I3Workspace 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "active", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("activeChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableActive"), default: None },
            ApiPropertyContract { name: "focused", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("focusedChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableFocused"), default: None },
            ApiPropertyContract { name: "id", ty: Some("int"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("idChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableId"), default: None },
            ApiPropertyContract { name: "lastIpcObject", ty: Some("QVariantMap"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("lastIpcObjectChanged"), read: Some("lastIpcObject"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "monitor", ty: Some("qs::i3::ipc::I3Monitor"), is_list: false, is_readonly: true, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("monitorChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableMonitor"), default: None },
            ApiPropertyContract { name: "name", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("nameChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableName"), default: None },
            ApiPropertyContract { name: "num", ty: Some("int"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("numberChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableNumber"), default: None },
            ApiPropertyContract { name: "number", ty: Some("int"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("numberChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableNumber"), default: None },
            ApiPropertyContract { name: "urgent", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("urgentChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableUrgent"), default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "activeChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "focusedChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "idChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "lastIpcObjectChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "monitorChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "nameChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "numberChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "urgentChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "activate",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onMonitorDestroyed",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Io",
        name: "DataStream",
        internal_name: "DataStream",
        kind: "cpp",
        source: "Io/quickshell-io.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Io/DataStream 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "parser", ty: Some("DataStreamParser"), is_list: false, is_readonly: false, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("readerChanged"), read: Some("reader"), write: Some("setReader"), reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "readerChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "onBytesAvailable",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onReaderDestroyed",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Io",
        name: "DataStreamParser",
        internal_name: "DataStreamParser",
        kind: "cpp",
        source: "Io/quickshell-io.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Io/DataStreamParser 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
        ],
        signals: &[
            ApiSignalContract {
                name: "read",
                params: &[
                    ApiParamContract { name: "data", ty: Some("QString"), is_list: false, is_pointer: false },
                ],
            },
        ],
        methods: &[
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Io",
        name: "FileView",
        internal_name: "FileView",
        kind: "qml",
        source: "Io/FileView.qml",
        prototype: Some("FileViewInternal"),
        access_semantics: None,
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Io/FileView 0.0"],
        export_revisions: &[],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "blockAllReads", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("this.__blockAllReads") },
            ApiPropertyContract { name: "blockLoading", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("this.__blockLoading") },
            ApiPropertyContract { name: "path", ty: Some("string"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("this.__path") },
            ApiPropertyContract { name: "preload", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("this.__preload") },
            ApiPropertyContract { name: "printErrors", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("this.__printErrors") },
        ],
        signals: &[
        ],
        methods: &[
            ApiMethodContract {
                name: "data",
                return_type: Some("var"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "text",
                return_type: Some("string"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Io",
        name: "FileViewAdapter",
        internal_name: "qs::io::FileViewAdapter",
        kind: "cpp",
        source: "Io/quickshell-io.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Io/FileViewAdapter 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
        ],
        signals: &[
            ApiSignalContract {
                name: "adapterUpdated",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "onDataChanged",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Io",
        name: "FileViewError",
        internal_name: "qs::io::FileViewError",
        kind: "cpp",
        source: "Io/quickshell-io.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: true,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Io/FileViewError 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
        ],
        signals: &[
        ],
        methods: &[
            ApiMethodContract {
                name: "toString",
                return_type: Some("QString"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "value", ty: Some("qs::io::FileViewError::Enum"), is_list: false, is_pointer: false },
                ],
            },
        ],
        enums: &[
            ApiEnumContract { name: "Enum", ty: Some("quint8"), values: &["Success", "Unknown", "FileNotFound", "PermissionDenied", "NotAFile"] },
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Io",
        name: "FileViewInternal",
        internal_name: "qs::io::FileView",
        kind: "cpp",
        source: "Io/quickshell-io.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: Some("adapter"),
        exports: &["Quickshell.Io/FileViewInternal 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "__blockAllReads", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("blockAllReadsChanged"), read: Some("blockAllReads"), write: Some("setBlockAllReads"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "__blockLoading", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("blockLoadingChanged"), read: Some("blockLoading"), write: Some("setBlockLoading"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "__data", ty: Some("QByteArray"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("internalDataChanged"), read: Some("data"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "__path", ty: Some("QString"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("pathChanged"), read: Some("path"), write: Some("setPath"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "__preload", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("preloadChanged"), read: Some("shouldPreload"), write: Some("setPreload"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "__printErrors", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("printErrorsChanged"), read: Some("default"), write: Some("default"), reset: None, bindable: Some("bindablePrintErrors"), default: None },
            ApiPropertyContract { name: "__text", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("internalTextChanged"), read: Some("text"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "adapter", ty: Some("FileViewAdapter"), is_list: false, is_readonly: false, is_pointer: true, is_constant: false, is_alias: false, is_default: true, notify: Some("adapterChanged"), read: Some("adapter"), write: Some("setAdapter"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "atomicWrites", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("blockWritesChanged"), read: Some("default"), write: Some("default"), reset: None, bindable: Some("bindableAtomicWrites"), default: None },
            ApiPropertyContract { name: "blockWrites", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("blockWritesChanged"), read: Some("default"), write: Some("default"), reset: None, bindable: Some("bindableBlockWrites"), default: None },
            ApiPropertyContract { name: "loaded", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("loadedOrAsyncChanged"), read: Some("isLoadedOrAsync"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "watchChanges", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("watchChangesChanged"), read: Some("default"), write: Some("default"), reset: None, bindable: Some("bindableWatchChanges"), default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "adapterChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "adapterUpdated",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "atomicWritesChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "blockAllReadsChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "blockLoadingChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "blockWritesChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "dataChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "fileChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "internalDataChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "internalTextChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "loadFailed",
                params: &[
                    ApiParamContract { name: "error", ty: Some("qs::io::FileViewError::Enum"), is_list: false, is_pointer: false },
                ],
            },
            ApiSignalContract {
                name: "loaded",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "loadedOrAsyncChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "pathChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "preloadChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "printErrorsChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "saveFailed",
                params: &[
                    ApiParamContract { name: "error", ty: Some("qs::io::FileViewError::Enum"), is_list: false, is_pointer: false },
                ],
            },
            ApiSignalContract {
                name: "saved",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "textChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "watchChangesChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "onAdapterDestroyed",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "operationFinished",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "reload",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "setData",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "data", ty: Some("QByteArray"), is_list: false, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "setText",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "text", ty: Some("QString"), is_list: false, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "waitForJob",
                return_type: Some("bool"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "writeAdapter",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Io",
        name: "IpcHandler",
        internal_name: "qs::io::ipc::IpcHandler",
        kind: "cpp",
        source: "Io/quickshell-io.qmltypes",
        prototype: Some("PostReloadHook"),
        access_semantics: Some("reference"),
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Io/IpcHandler 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "enabled", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("enabledChanged"), read: Some("enabled"), write: Some("setEnabled"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "target", ty: Some("QString"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("targetChanged"), read: Some("target"), write: Some("setTarget"), reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "enabledChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "targetChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "onSignalTriggered",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: true,
                params: &[
                    ApiParamContract { name: "signal", ty: Some("QString"), is_list: false, is_pointer: false },
                    ApiParamContract { name: "value", ty: Some("QString"), is_list: false, is_pointer: false },
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Io",
        name: "JsonAdapter",
        internal_name: "qs::io::JsonAdapter",
        kind: "cpp",
        source: "Io/quickshell-io.qmltypes",
        prototype: Some("qs::io::FileViewAdapter"),
        access_semantics: Some("reference"),
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Io/JsonAdapter 0.0"],
        export_revisions: &[0],
        interfaces: &["QQmlParserStatus"],
        properties: &[
        ],
        signals: &[
        ],
        methods: &[
            ApiMethodContract {
                name: "onPropertyChanged",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Io",
        name: "JsonObject",
        internal_name: "qs::io::JsonObject",
        kind: "cpp",
        source: "Io/quickshell-io.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Io/JsonObject 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
        ],
        signals: &[
        ],
        methods: &[
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Io",
        name: "Process",
        internal_name: "Process",
        kind: "cpp",
        source: "Io/quickshell-io.qmltypes",
        prototype: Some("PostReloadHook"),
        access_semantics: Some("reference"),
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Io/Process 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "clearEnvironment", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("environmentClearChanged"), read: Some("environmentCleared"), write: Some("setEnvironmentCleared"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "command", ty: Some("QString"), is_list: true, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("commandChanged"), read: Some("command"), write: Some("setCommand"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "environment", ty: Some("QVariantHash"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("environmentChanged"), read: Some("environment"), write: Some("setEnvironment"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "processId", ty: Some("QVariant"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("processIdChanged"), read: Some("processId"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "running", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("runningChanged"), read: Some("isRunning"), write: Some("setRunning"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "stderr", ty: Some("DataStreamParser"), is_list: false, is_readonly: false, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("stderrParserChanged"), read: Some("stderrParser"), write: Some("setStderrParser"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "stdinEnabled", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("stdinEnabledChanged"), read: Some("stdinEnabled"), write: Some("setStdinEnabled"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "stdout", ty: Some("DataStreamParser"), is_list: false, is_readonly: false, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("stdoutParserChanged"), read: Some("stdoutParser"), write: Some("setStdoutParser"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "workingDirectory", ty: Some("QString"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("workingDirectoryChanged"), read: Some("workingDirectory"), write: Some("setWorkingDirectory"), reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "commandChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "environmentChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "environmentClearChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "exited",
                params: &[
                    ApiParamContract { name: "exitCode", ty: Some("int"), is_list: false, is_pointer: false },
                    ApiParamContract { name: "exitStatus", ty: Some("QProcess::ExitStatus"), is_list: false, is_pointer: false },
                ],
            },
            ApiSignalContract {
                name: "processIdChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "runningChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "started",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "stderrParserChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "stdinEnabledChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "stdoutParserChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "workingDirectoryChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "exec",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "command", ty: Some("QString"), is_list: true, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "exec",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "context", ty: Some("qs::io::process::ProcessContext"), is_list: false, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "onErrorOccurred",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "error", ty: Some("QProcess::ProcessError"), is_list: false, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "onFinished",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "exitCode", ty: Some("int"), is_list: false, is_pointer: false },
                    ApiParamContract { name: "exitStatus", ty: Some("QProcess::ExitStatus"), is_list: false, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "onGlobalWorkingDirectoryChanged",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onStarted",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onStderrParserDestroyed",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onStderrReadyRead",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onStdoutParserDestroyed",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onStdoutReadyRead",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "signal",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "signal", ty: Some("int"), is_list: false, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "startDetached",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "write",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "data", ty: Some("QString"), is_list: false, is_pointer: false },
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Io",
        name: "Socket",
        internal_name: "Socket",
        kind: "cpp",
        source: "Io/quickshell-io.qmltypes",
        prototype: Some("DataStream"),
        access_semantics: Some("reference"),
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Io/Socket 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "connected", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("connectionStateChanged"), read: Some("isConnected"), write: Some("setConnected"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "path", ty: Some("QString"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("pathChanged"), read: Some("path"), write: Some("setPath"), reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "connectionStateChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "error",
                params: &[
                    ApiParamContract { name: "error", ty: Some("QLocalSocket::LocalSocketError"), is_list: false, is_pointer: false },
                ],
            },
            ApiSignalContract {
                name: "pathChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "flush",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onSocketConnected",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onSocketDisconnected",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onSocketError",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "error", ty: Some("QLocalSocket::LocalSocketError"), is_list: false, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "write",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "data", ty: Some("QString"), is_list: false, is_pointer: false },
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Io",
        name: "SocketServer",
        internal_name: "SocketServer",
        kind: "cpp",
        source: "Io/quickshell-io.qmltypes",
        prototype: Some("Reloadable"),
        access_semantics: Some("reference"),
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Io/SocketServer 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "active", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("activeStatusChanged"), read: Some("isActive"), write: Some("setActive"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "handler", ty: Some("QQmlComponent"), is_list: false, is_readonly: false, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("handlerChanged"), read: Some("handler"), write: Some("setHandler"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "path", ty: Some("QString"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("pathChanged"), read: Some("path"), write: Some("setPath"), reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "activeStatusChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "handlerChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "pathChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "onNewConnection",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Io",
        name: "SplitParser",
        internal_name: "SplitParser",
        kind: "cpp",
        source: "Io/quickshell-io.qmltypes",
        prototype: Some("DataStreamParser"),
        access_semantics: Some("reference"),
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Io/SplitParser 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "splitMarker", ty: Some("QString"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("splitMarkerChanged"), read: Some("splitMarker"), write: Some("setSplitMarker"), reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "splitMarkerChanged",
                params: &[
                ],
            },
        ],
        methods: &[
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Io",
        name: "StdioCollector",
        internal_name: "StdioCollector",
        kind: "cpp",
        source: "Io/quickshell-io.qmltypes",
        prototype: Some("DataStreamParser"),
        access_semantics: Some("reference"),
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Io/StdioCollector 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "data", ty: Some("QByteArray"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("dataChanged"), read: Some("data"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "text", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("dataChanged"), read: Some("text"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "waitForEnd", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("waitForEndChanged"), read: Some("waitForEnd"), write: Some("setWaitForEnd"), reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "dataChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "streamFinished",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "waitForEndChanged",
                params: &[
                ],
            },
        ],
        methods: &[
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Io",
        name: "processContext",
        internal_name: "qs::io::process::ProcessContext",
        kind: "cpp",
        source: "Io/quickshell-io.qmltypes",
        prototype: None,
        access_semantics: Some("value"),
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Io/processContext 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "clearEnvironment", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: None, read: None, write: Some("setClearEnvironment"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "command", ty: Some("QString"), is_list: true, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: None, read: None, write: Some("setCommand"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "environment", ty: Some("QVariantHash"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: None, read: None, write: Some("setEnvironment"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "unbindStdout", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: None, read: None, write: Some("setUnbindStdout"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "workingDirectory", ty: Some("QString"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: None, read: None, write: Some("setWorkingDirectory"), reset: None, bindable: None, default: None },
        ],
        signals: &[
        ],
        methods: &[
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Networking",
        name: "ConnectionFailReason",
        internal_name: "qs::network::ConnectionFailReason",
        kind: "cpp",
        source: "Networking/quickshell-network.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: true,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Networking/ConnectionFailReason 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
        ],
        signals: &[
        ],
        methods: &[
            ApiMethodContract {
                name: "toString",
                return_type: Some("QString"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "reason", ty: Some("ConnectionFailReason::Enum"), is_list: false, is_pointer: false },
                ],
            },
        ],
        enums: &[
            ApiEnumContract { name: "Enum", ty: Some("quint8"), values: &["Unknown", "NoSecrets", "WifiClientDisconnected", "WifiClientFailed", "WifiAuthTimeout", "WifiNetworkLost"] },
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Networking",
        name: "ConnectionState",
        internal_name: "qs::network::ConnectionState",
        kind: "cpp",
        source: "Networking/quickshell-network.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: true,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Networking/ConnectionState 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
        ],
        signals: &[
        ],
        methods: &[
            ApiMethodContract {
                name: "toString",
                return_type: Some("QString"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "state", ty: Some("ConnectionState::Enum"), is_list: false, is_pointer: false },
                ],
            },
        ],
        enums: &[
            ApiEnumContract { name: "Enum", ty: Some("quint8"), values: &["Unknown", "Connecting", "Connected", "Disconnecting", "Disconnected"] },
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Networking",
        name: "DeviceType",
        internal_name: "qs::network::DeviceType",
        kind: "cpp",
        source: "Networking/quickshell-network.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: true,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Networking/DeviceType 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
        ],
        signals: &[
        ],
        methods: &[
            ApiMethodContract {
                name: "toString",
                return_type: Some("QString"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "type", ty: Some("DeviceType::Enum"), is_list: false, is_pointer: false },
                ],
            },
        ],
        enums: &[
            ApiEnumContract { name: "Enum", ty: Some("quint8"), values: &["None", "Wifi", "Wired"] },
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Networking",
        name: "Network",
        internal_name: "qs::network::Network",
        kind: "cpp",
        source: "Networking/quickshell-network.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Networking/Network 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "connected", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("connectedChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableConnected"), default: None },
            ApiPropertyContract { name: "device", ty: Some("NetworkDevice"), is_list: false, is_readonly: true, is_pointer: true, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("device"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "known", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("knownChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableKnown"), default: None },
            ApiPropertyContract { name: "name", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("nameChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableName"), default: None },
            ApiPropertyContract { name: "nmSettings", ty: Some("QList<NMSettings*>"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("nmSettingsChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableNmSettings"), default: None },
            ApiPropertyContract { name: "state", ty: Some("ConnectionState::Enum"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("stateChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableState"), default: None },
            ApiPropertyContract { name: "stateChanging", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("stateChangingChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableStateChanging"), default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "connectedChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "connectionFailed",
                params: &[
                    ApiParamContract { name: "reason", ty: Some("ConnectionFailReason::Enum"), is_list: false, is_pointer: false },
                ],
            },
            ApiSignalContract {
                name: "knownChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "nameChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "nmSettingsChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "requestConnect",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "requestConnectWithSettings",
                params: &[
                    ApiParamContract { name: "settings", ty: Some("NMSettings"), is_list: false, is_pointer: true },
                ],
            },
            ApiSignalContract {
                name: "requestDisconnect",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "requestForget",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "stateChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "stateChangingChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "connect",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "connectWithSettings",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "settings", ty: Some("NMSettings"), is_list: false, is_pointer: true },
                ],
            },
            ApiMethodContract {
                name: "disconnect",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "forget",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Networking",
        name: "NetworkBackendType",
        internal_name: "qs::network::NetworkBackendType",
        kind: "cpp",
        source: "Networking/quickshell-network.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: true,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Networking/NetworkBackendType 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
        ],
        signals: &[
        ],
        methods: &[
            ApiMethodContract {
                name: "toString",
                return_type: Some("QString"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "type", ty: Some("NetworkBackendType::Enum"), is_list: false, is_pointer: false },
                ],
            },
        ],
        enums: &[
            ApiEnumContract { name: "Enum", ty: Some("quint8"), values: &["None", "NetworkManager"] },
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Networking",
        name: "NetworkConnectivity",
        internal_name: "qs::network::NetworkConnectivity",
        kind: "cpp",
        source: "Networking/quickshell-network.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: true,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Networking/NetworkConnectivity 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
        ],
        signals: &[
        ],
        methods: &[
            ApiMethodContract {
                name: "toString",
                return_type: Some("QString"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "conn", ty: Some("NetworkConnectivity::Enum"), is_list: false, is_pointer: false },
                ],
            },
        ],
        enums: &[
            ApiEnumContract { name: "Enum", ty: Some("quint8"), values: &["Unknown", "None", "Portal", "Limited", "Full"] },
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Networking",
        name: "NetworkDevice",
        internal_name: "qs::network::NetworkDevice",
        kind: "cpp",
        source: "Networking/quickshell-network.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Networking/NetworkDevice 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "address", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("addressChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableAddress"), default: None },
            ApiPropertyContract { name: "autoconnect", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("autoconnectChanged"), read: Some("autoconnect"), write: Some("setAutoconnect"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "connected", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("connectedChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableConnected"), default: None },
            ApiPropertyContract { name: "name", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("nameChanged"), read: Some("name"), write: None, reset: None, bindable: Some("bindableName"), default: None },
            ApiPropertyContract { name: "networks", ty: Some("UntypedObjectModel"), is_list: false, is_readonly: true, is_pointer: true, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("networks"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "nmManaged", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("nmManagedChanged"), read: Some("nmManaged"), write: Some("setNmManaged"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "state", ty: Some("qs::network::ConnectionState::Enum"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("stateChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableState"), default: None },
            ApiPropertyContract { name: "type", ty: Some("DeviceType::Enum"), is_list: false, is_readonly: true, is_pointer: false, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("type"), write: None, reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "addressChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "autoconnectChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "connectedChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "nameChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "nmManagedChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "requestDisconnect",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "requestSetAutoconnect",
                params: &[
                    ApiParamContract { name: "autoconnect", ty: Some("bool"), is_list: false, is_pointer: false },
                ],
            },
            ApiSignalContract {
                name: "requestSetNmManaged",
                params: &[
                    ApiParamContract { name: "managed", ty: Some("bool"), is_list: false, is_pointer: false },
                ],
            },
            ApiSignalContract {
                name: "stateChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "disconnect",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Networking",
        name: "Networking",
        internal_name: "qs::network::NetworkingQml",
        kind: "cpp",
        source: "Networking/quickshell-network.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: true,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Networking/Networking 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "backend", ty: Some("qs::network::NetworkBackendType::Enum"), is_list: false, is_readonly: true, is_pointer: false, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("backend"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "canCheckConnectivity", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("canCheckConnectivityChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableCanCheckConnectivity"), default: None },
            ApiPropertyContract { name: "connectivity", ty: Some("qs::network::NetworkConnectivity::Enum"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("connectivityChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableConnectivity"), default: None },
            ApiPropertyContract { name: "connectivityCheckEnabled", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("connectivityCheckEnabledChanged"), read: Some("connectivityCheckEnabled"), write: Some("setConnectivityCheckEnabled"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "devices", ty: Some("UntypedObjectModel"), is_list: false, is_readonly: true, is_pointer: true, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("devices"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "wifiEnabled", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("wifiEnabledChanged"), read: Some("wifiEnabled"), write: Some("setWifiEnabled"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "wifiHardwareEnabled", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("wifiHardwareEnabledChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableWifiHardwareEnabled"), default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "canCheckConnectivityChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "connectivityChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "connectivityCheckEnabledChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "wifiEnabledChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "wifiHardwareEnabledChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "checkConnectivity",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Networking",
        name: "WifiDevice",
        internal_name: "qs::network::WifiDevice",
        kind: "cpp",
        source: "Networking/quickshell-network.qmltypes",
        prototype: Some("qs::network::NetworkDevice"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Networking/WifiDevice 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "mode", ty: Some("WifiDeviceMode::Enum"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("modeChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableMode"), default: None },
            ApiPropertyContract { name: "scannerEnabled", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("scannerEnabledChanged"), read: Some("scannerEnabled"), write: Some("setScannerEnabled"), reset: None, bindable: Some("bindableScannerEnabled"), default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "modeChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "scannerEnabledChanged",
                params: &[
                    ApiParamContract { name: "enabled", ty: Some("bool"), is_list: false, is_pointer: false },
                ],
            },
        ],
        methods: &[
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Networking",
        name: "WifiDeviceMode",
        internal_name: "qs::network::WifiDeviceMode",
        kind: "cpp",
        source: "Networking/quickshell-network.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: true,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Networking/WifiDeviceMode 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
        ],
        signals: &[
        ],
        methods: &[
            ApiMethodContract {
                name: "toString",
                return_type: Some("QString"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "mode", ty: Some("WifiDeviceMode::Enum"), is_list: false, is_pointer: false },
                ],
            },
        ],
        enums: &[
            ApiEnumContract { name: "Enum", ty: Some("quint8"), values: &["AdHoc", "Station", "AccessPoint", "Mesh", "Unknown"] },
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Networking",
        name: "WifiNetwork",
        internal_name: "qs::network::WifiNetwork",
        kind: "cpp",
        source: "Networking/quickshell-network.qmltypes",
        prototype: Some("qs::network::Network"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Networking/WifiNetwork 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "security", ty: Some("WifiSecurityType::Enum"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("securityChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableSecurity"), default: None },
            ApiPropertyContract { name: "signalStrength", ty: Some("double"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("signalStrengthChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableSignalStrength"), default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "requestConnectWithPsk",
                params: &[
                    ApiParamContract { name: "psk", ty: Some("QString"), is_list: false, is_pointer: false },
                ],
            },
            ApiSignalContract {
                name: "securityChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "signalStrengthChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "connectWithPsk",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "psk", ty: Some("QString"), is_list: false, is_pointer: false },
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Networking",
        name: "WifiSecurityType",
        internal_name: "qs::network::WifiSecurityType",
        kind: "cpp",
        source: "Networking/quickshell-network.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: true,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Networking/WifiSecurityType 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
        ],
        signals: &[
        ],
        methods: &[
            ApiMethodContract {
                name: "toString",
                return_type: Some("QString"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "type", ty: Some("WifiSecurityType::Enum"), is_list: false, is_pointer: false },
                ],
            },
        ],
        enums: &[
            ApiEnumContract { name: "Enum", ty: Some("quint8"), values: &["Wpa3SuiteB192", "Sae", "Wpa2Eap", "Wpa2Psk", "WpaEap", "WpaPsk", "StaticWep", "DynamicWep", "Leap", "Owe", "Open", "Unknown"] },
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Networking",
        name: "WiredDevice",
        internal_name: "qs::network::WiredDevice",
        kind: "cpp",
        source: "Networking/quickshell-network.qmltypes",
        prototype: Some("qs::network::NetworkDevice"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Networking/WiredDevice 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "hasLink", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("hasLinkChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableHasLink"), default: None },
            ApiPropertyContract { name: "linkSpeed", ty: Some("uint"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("linkSpeedChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableLinkSpeed"), default: None },
            ApiPropertyContract { name: "network", ty: Some("Network"), is_list: false, is_readonly: true, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("networkChanged"), read: Some("network"), write: None, reset: None, bindable: Some("bindableNetwork"), default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "hasLinkChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "linkSpeedChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "networkChanged",
                params: &[
                ],
            },
        ],
        methods: &[
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Services.Greetd",
        name: "Greetd",
        internal_name: "Greetd",
        kind: "cpp",
        source: "Services/Greetd/quickshell-service-greetd.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: true,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Services.Greetd/Greetd 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "available", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("isAvailable"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "state", ty: Some("GreetdState::Enum"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("stateChanged"), read: Some("state"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "user", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("userChanged"), read: Some("user"), write: None, reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "authFailure",
                params: &[
                    ApiParamContract { name: "message", ty: Some("QString"), is_list: false, is_pointer: false },
                ],
            },
            ApiSignalContract {
                name: "authMessage",
                params: &[
                    ApiParamContract { name: "message", ty: Some("QString"), is_list: false, is_pointer: false },
                    ApiParamContract { name: "error", ty: Some("bool"), is_list: false, is_pointer: false },
                    ApiParamContract { name: "responseRequired", ty: Some("bool"), is_list: false, is_pointer: false },
                    ApiParamContract { name: "echoResponse", ty: Some("bool"), is_list: false, is_pointer: false },
                ],
            },
            ApiSignalContract {
                name: "error",
                params: &[
                    ApiParamContract { name: "error", ty: Some("QString"), is_list: false, is_pointer: false },
                ],
            },
            ApiSignalContract {
                name: "launched",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "readyToLaunch",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "stateChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "userChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "cancelSession",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "createSession",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "user", ty: Some("QString"), is_list: false, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "launch",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "command", ty: Some("QString"), is_list: true, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "launch",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "command", ty: Some("QString"), is_list: true, is_pointer: false },
                    ApiParamContract { name: "environment", ty: Some("QString"), is_list: true, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "launch",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "command", ty: Some("QString"), is_list: true, is_pointer: false },
                    ApiParamContract { name: "environment", ty: Some("QString"), is_list: true, is_pointer: false },
                    ApiParamContract { name: "quit", ty: Some("bool"), is_list: false, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "respond",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "response", ty: Some("QString"), is_list: false, is_pointer: false },
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Services.Greetd",
        name: "GreetdState",
        internal_name: "GreetdState",
        kind: "cpp",
        source: "Services/Greetd/quickshell-service-greetd.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: true,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Services.Greetd/GreetdState 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
        ],
        signals: &[
        ],
        methods: &[
            ApiMethodContract {
                name: "toString",
                return_type: Some("QString"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "value", ty: Some("GreetdState::Enum"), is_list: false, is_pointer: false },
                ],
            },
        ],
        enums: &[
            ApiEnumContract { name: "Enum", ty: Some("quint8"), values: &["Inactive", "Authenticating", "ReadyToLaunch", "Launching", "Launched"] },
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Services.Mpris",
        name: "Mpris",
        internal_name: "qs::service::mpris::MprisQml",
        kind: "cpp",
        source: "Services/Mpris/quickshell-service-mpris.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: true,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Services.Mpris/Mpris 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "players", ty: Some("UntypedObjectModel"), is_list: false, is_readonly: true, is_pointer: true, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("players"), write: None, reset: None, bindable: None, default: None },
        ],
        signals: &[
        ],
        methods: &[
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Services.Mpris",
        name: "MprisLoopState",
        internal_name: "qs::service::mpris::MprisLoopState",
        kind: "cpp",
        source: "Services/Mpris/quickshell-service-mpris.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: true,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Services.Mpris/MprisLoopState 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
        ],
        signals: &[
        ],
        methods: &[
            ApiMethodContract {
                name: "toString",
                return_type: Some("QString"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "status", ty: Some("qs::service::mpris::MprisLoopState::Enum"), is_list: false, is_pointer: false },
                ],
            },
        ],
        enums: &[
            ApiEnumContract { name: "Enum", ty: Some("quint8"), values: &["None", "Track", "Playlist"] },
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Services.Mpris",
        name: "MprisPlaybackState",
        internal_name: "qs::service::mpris::MprisPlaybackState",
        kind: "cpp",
        source: "Services/Mpris/quickshell-service-mpris.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: true,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Services.Mpris/MprisPlaybackState 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
        ],
        signals: &[
        ],
        methods: &[
            ApiMethodContract {
                name: "toString",
                return_type: Some("QString"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "status", ty: Some("qs::service::mpris::MprisPlaybackState::Enum"), is_list: false, is_pointer: false },
                ],
            },
        ],
        enums: &[
            ApiEnumContract { name: "Enum", ty: Some("quint8"), values: &["Stopped", "Playing", "Paused"] },
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Services.Mpris",
        name: "MprisPlayer",
        internal_name: "qs::service::mpris::MprisPlayer",
        kind: "cpp",
        source: "Services/Mpris/quickshell-service-mpris.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Services.Mpris/MprisPlayer 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "canControl", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("canControlChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableCanControl"), default: None },
            ApiPropertyContract { name: "canGoNext", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("canGoNextChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableCanGoNext"), default: None },
            ApiPropertyContract { name: "canGoPrevious", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("canGoPreviousChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableCanGoPrevious"), default: None },
            ApiPropertyContract { name: "canPause", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("canPauseChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableCanPause"), default: None },
            ApiPropertyContract { name: "canPlay", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("canPlayChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableCanPlay"), default: None },
            ApiPropertyContract { name: "canQuit", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("canQuitChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableCanQuit"), default: None },
            ApiPropertyContract { name: "canRaise", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("canRaiseChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableCanRaise"), default: None },
            ApiPropertyContract { name: "canSeek", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("canSeekChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableCanSeek"), default: None },
            ApiPropertyContract { name: "canSetFullscreen", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("canSetFullscreenChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableCanSetFullscreen"), default: None },
            ApiPropertyContract { name: "canTogglePlaying", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("canTogglePlayingChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableCanTogglePlaying"), default: None },
            ApiPropertyContract { name: "dbusName", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("address"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "desktopEntry", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("desktopEntryChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableDesktopEntry"), default: None },
            ApiPropertyContract { name: "fullscreen", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("fullscreenChanged"), read: Some("fullscreen"), write: Some("setFullscreen"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "identity", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("identityChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableIdentity"), default: None },
            ApiPropertyContract { name: "isPlaying", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("isPlayingChanged"), read: Some("isPlaying"), write: Some("setPlaying"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "length", ty: Some("double"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("lengthChanged"), read: Some("length"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "lengthSupported", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("lengthSupportedChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableLengthSupported"), default: None },
            ApiPropertyContract { name: "loopState", ty: Some("qs::service::mpris::MprisLoopState::Enum"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("loopStateChanged"), read: Some("loopState"), write: Some("setLoopState"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "loopSupported", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("loopSupportedChanged"), read: Some("loopSupported"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "maxRate", ty: Some("double"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("maxRateChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableMaxRate"), default: None },
            ApiPropertyContract { name: "metadata", ty: Some("QVariantMap"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("metadataChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableMetadata"), default: None },
            ApiPropertyContract { name: "minRate", ty: Some("double"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("minRateChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableMinRate"), default: None },
            ApiPropertyContract { name: "playbackState", ty: Some("qs::service::mpris::MprisPlaybackState::Enum"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("playbackStateChanged"), read: Some("playbackState"), write: Some("setPlaybackState"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "position", ty: Some("double"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("positionChanged"), read: Some("position"), write: Some("setPosition"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "positionSupported", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("positionSupportedChanged"), read: Some("positionSupported"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "rate", ty: Some("double"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("rateChanged"), read: Some("rate"), write: Some("setRate"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "shuffle", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("shuffleChanged"), read: Some("shuffle"), write: Some("setShuffle"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "shuffleSupported", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("shuffleSupportedChanged"), read: Some("shuffleSupported"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "supportedMimeTypes", ty: Some("QString"), is_list: true, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("supportedMimeTypesChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableSupportedMimeTypes"), default: None },
            ApiPropertyContract { name: "supportedUriSchemes", ty: Some("QString"), is_list: true, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("supportedUriSchemesChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableSupportedUriSchemes"), default: None },
            ApiPropertyContract { name: "trackAlbum", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("trackAlbumChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableTrackAlbum"), default: None },
            ApiPropertyContract { name: "trackAlbumArtist", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("trackAlbumArtistChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableTrackAlbumArtist"), default: None },
            ApiPropertyContract { name: "trackArtUrl", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("trackArtUrlChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableTrackArtUrl"), default: None },
            ApiPropertyContract { name: "trackArtist", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("trackArtistChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableTrackArtist"), default: None },
            ApiPropertyContract { name: "trackArtists", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("trackArtistChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableTrackArtist"), default: None },
            ApiPropertyContract { name: "trackTitle", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("trackTitleChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableTrackTitle"), default: None },
            ApiPropertyContract { name: "uniqueId", ty: Some("uint"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("uniqueIdChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableUniqueId"), default: None },
            ApiPropertyContract { name: "volume", ty: Some("double"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("volumeChanged"), read: Some("volume"), write: Some("setVolume"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "volumeSupported", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("volumeSupportedChanged"), read: Some("volumeSupported"), write: None, reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "canControlChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "canGoNextChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "canGoPreviousChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "canPauseChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "canPlayChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "canQuitChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "canRaiseChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "canSeekChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "canSetFullscreenChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "canTogglePlayingChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "desktopEntryChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "fullscreenChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "identityChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "isPlayingChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "lengthChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "lengthSupportedChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "loopStateChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "loopSupportedChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "maxRateChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "metadataChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "minRateChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "playbackStateChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "positionChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "positionSupportedChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "postTrackChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "rateChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "ready",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "shuffleChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "shuffleSupportedChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "supportedMimeTypesChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "supportedUriSchemesChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "trackAlbumArtistChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "trackAlbumChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "trackArtUrlChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "trackArtistChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "trackChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "trackTitleChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "uniqueIdChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "volumeChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "volumeSupportedChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "next",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onExportedPositionChanged",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onGetAllFinished",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onSeek",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "time", ty: Some("qlonglong"), is_list: false, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "openUri",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "uri", ty: Some("QString"), is_list: false, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "pause",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "play",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "previous",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "quit",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "raise",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "seek",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "offset", ty: Some("double"), is_list: false, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "stop",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "togglePlaying",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Services.Notifications",
        name: "Notification",
        internal_name: "qs::service::notifications::Notification",
        kind: "cpp",
        source: "Services/Notifications/quickshell-service-notifications.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Services.Notifications/Notification 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "actions", ty: Some("QList<qs::service::notifications::NotificationAction*>"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("actionsChanged"), read: Some("actions"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "appIcon", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("appIconChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableAppIcon"), default: None },
            ApiPropertyContract { name: "appName", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("appNameChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableAppName"), default: None },
            ApiPropertyContract { name: "body", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("bodyChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableBody"), default: None },
            ApiPropertyContract { name: "desktopEntry", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("desktopEntryChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableDesktopEntry"), default: None },
            ApiPropertyContract { name: "expireTimeout", ty: Some("double"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("expireTimeoutChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableExpireTimeout"), default: None },
            ApiPropertyContract { name: "hasActionIcons", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("hasActionIconsChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableHasActionIcons"), default: None },
            ApiPropertyContract { name: "hasInlineReply", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("hasInlineReplyChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableHasInlineReply"), default: None },
            ApiPropertyContract { name: "hints", ty: Some("QVariantMap"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("hintsChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableHints"), default: None },
            ApiPropertyContract { name: "id", ty: Some("uint"), is_list: false, is_readonly: true, is_pointer: false, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("id"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "image", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("imageChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableImage"), default: None },
            ApiPropertyContract { name: "inlineReplyPlaceholder", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("inlineReplyPlaceholderChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableInlineReplyPlaceholder"), default: None },
            ApiPropertyContract { name: "lastGeneration", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("isLastGeneration"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "resident", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("residentChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableResident"), default: None },
            ApiPropertyContract { name: "summary", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("summaryChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableSummary"), default: None },
            ApiPropertyContract { name: "tracked", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("trackedChanged"), read: Some("isTracked"), write: Some("setTracked"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "transient", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("transientChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableTransient"), default: None },
            ApiPropertyContract { name: "urgency", ty: Some("qs::service::notifications::NotificationUrgency::Enum"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("urgencyChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableUrgency"), default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "actionsChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "appIconChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "appNameChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "bodyChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "closed",
                params: &[
                    ApiParamContract { name: "reason", ty: Some("qs::service::notifications::NotificationCloseReason::Enum"), is_list: false, is_pointer: false },
                ],
            },
            ApiSignalContract {
                name: "desktopEntryChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "expireTimeoutChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "hasActionIconsChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "hasInlineReplyChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "hintsChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "imageChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "inlineReplyPlaceholderChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "residentChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "summaryChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "trackedChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "transientChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "urgencyChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "dismiss",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "expire",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "sendInlineReply",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "replyText", ty: Some("QString"), is_list: false, is_pointer: false },
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Services.Notifications",
        name: "NotificationAction",
        internal_name: "qs::service::notifications::NotificationAction",
        kind: "cpp",
        source: "Services/Notifications/quickshell-service-notifications.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Services.Notifications/NotificationAction 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "identifier", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("identifier"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "text", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("textChanged"), read: Some("text"), write: None, reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "textChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "invoke",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Services.Notifications",
        name: "NotificationCloseReason",
        internal_name: "qs::service::notifications::NotificationCloseReason",
        kind: "cpp",
        source: "Services/Notifications/quickshell-service-notifications.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: true,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Services.Notifications/NotificationCloseReason 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
        ],
        signals: &[
        ],
        methods: &[
            ApiMethodContract {
                name: "toString",
                return_type: Some("QString"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "value", ty: Some("qs::service::notifications::NotificationCloseReason::Enum"), is_list: false, is_pointer: false },
                ],
            },
        ],
        enums: &[
            ApiEnumContract { name: "Enum", ty: Some("quint8"), values: &["Expired", "Dismissed", "CloseRequested"] },
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Services.Notifications",
        name: "NotificationServer",
        internal_name: "qs::service::notifications::NotificationServerQml",
        kind: "cpp",
        source: "Services/Notifications/quickshell-service-notifications.qmltypes",
        prototype: Some("PostReloadHook"),
        access_semantics: Some("reference"),
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Services.Notifications/NotificationServer 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "actionIconsSupported", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("actionIconsSupportedChanged"), read: Some("actionIconsSupported"), write: Some("setActionIconsSupported"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "actionsSupported", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("actionsSupportedChanged"), read: Some("actionsSupported"), write: Some("setActionsSupported"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "bodyHyperlinksSupported", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("bodyHyperlinksSupportedChanged"), read: Some("bodyHyperlinksSupported"), write: Some("setBodyHyperlinksSupported"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "bodyImagesSupported", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("bodyImagesSupportedChanged"), read: Some("bodyImagesSupported"), write: Some("setBodyImagesSupported"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "bodyMarkupSupported", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("bodyMarkupSupportedChanged"), read: Some("bodyMarkupSupported"), write: Some("setBodyMarkupSupported"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "bodySupported", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("bodySupportedChanged"), read: Some("bodySupported"), write: Some("setBodySupported"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "extraHints", ty: Some("QString"), is_list: true, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("extraHintsChanged"), read: Some("extraHints"), write: Some("setExtraHints"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "imageSupported", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("imageSupportedChanged"), read: Some("imageSupported"), write: Some("setImageSupported"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "inlineReplySupported", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("inlineReplySupportedChanged"), read: Some("inlineReplySupported"), write: Some("setInlineReplySupported"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "keepOnReload", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("keepOnReloadChanged"), read: Some("keepOnReload"), write: Some("setKeepOnReload"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "persistenceSupported", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("persistenceSupportedChanged"), read: Some("persistenceSupported"), write: Some("setPersistenceSupported"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "trackedNotifications", ty: Some("UntypedObjectModel"), is_list: false, is_readonly: true, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("trackedNotificationsChanged"), read: Some("trackedNotifications"), write: None, reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "actionIconsSupportedChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "actionsSupportedChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "bodyHyperlinksSupportedChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "bodyImagesSupportedChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "bodyMarkupSupportedChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "bodySupportedChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "extraHintsChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "imageSupportedChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "inlineReplySupportedChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "keepOnReloadChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "notification",
                params: &[
                    ApiParamContract { name: "notification", ty: Some("qs::service::notifications::Notification"), is_list: false, is_pointer: true },
                ],
            },
            ApiSignalContract {
                name: "persistenceSupportedChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "trackedNotificationsChanged",
                params: &[
                ],
            },
        ],
        methods: &[
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Services.Notifications",
        name: "NotificationUrgency",
        internal_name: "qs::service::notifications::NotificationUrgency",
        kind: "cpp",
        source: "Services/Notifications/quickshell-service-notifications.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: true,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Services.Notifications/NotificationUrgency 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
        ],
        signals: &[
        ],
        methods: &[
            ApiMethodContract {
                name: "toString",
                return_type: Some("QString"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "value", ty: Some("qs::service::notifications::NotificationUrgency::Enum"), is_list: false, is_pointer: false },
                ],
            },
        ],
        enums: &[
            ApiEnumContract { name: "Enum", ty: Some("quint8"), values: &["Low", "Normal", "Critical"] },
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Services.Pam",
        name: "PamContext",
        internal_name: "PamContext",
        kind: "cpp",
        source: "Services/Pam/quickshell-service-pam.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Services.Pam/PamContext 0.0"],
        export_revisions: &[0],
        interfaces: &["QQmlParserStatus"],
        properties: &[
            ApiPropertyContract { name: "active", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("activeChanged"), read: Some("isActive"), write: Some("setActive"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "config", ty: Some("QString"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("configChanged"), read: Some("config"), write: Some("setConfig"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "configDirectory", ty: Some("QString"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("configDirectoryChanged"), read: Some("configDirectory"), write: Some("setConfigDirectory"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "message", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("messageChanged"), read: Some("message"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "messageIsError", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("messageIsErrorChanged"), read: Some("messageIsError"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "responseRequired", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("responseRequiredChanged"), read: Some("isResponseRequired"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "responseVisible", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("responseVisibleChanged"), read: Some("isResponseVisible"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "user", ty: Some("QString"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("userChanged"), read: Some("user"), write: Some("setUser"), reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "activeChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "completed",
                params: &[
                    ApiParamContract { name: "result", ty: Some("PamResult::Enum"), is_list: false, is_pointer: false },
                ],
            },
            ApiSignalContract {
                name: "configChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "configDirectoryChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "error",
                params: &[
                    ApiParamContract { name: "error", ty: Some("PamError::Enum"), is_list: false, is_pointer: false },
                ],
            },
            ApiSignalContract {
                name: "messageChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "messageIsErrorChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "pamMessage",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "responseRequiredChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "responseVisibleChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "userChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "abort",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onCompleted",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "result", ty: Some("PamResult::Enum"), is_list: false, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "onError",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "error", ty: Some("PamError::Enum"), is_list: false, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "onMessage",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "message", ty: Some("QString"), is_list: false, is_pointer: false },
                    ApiParamContract { name: "isError", ty: Some("bool"), is_list: false, is_pointer: false },
                    ApiParamContract { name: "responseRequired", ty: Some("bool"), is_list: false, is_pointer: false },
                    ApiParamContract { name: "responseVisible", ty: Some("bool"), is_list: false, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "respond",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "response", ty: Some("QString"), is_list: false, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "start",
                return_type: Some("bool"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Services.Pam",
        name: "PamError",
        internal_name: "PamError",
        kind: "cpp",
        source: "Services/Pam/quickshell-service-pam.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: true,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Services.Pam/PamError 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
        ],
        signals: &[
        ],
        methods: &[
            ApiMethodContract {
                name: "toString",
                return_type: Some("QString"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "value", ty: Some("PamError::Enum"), is_list: false, is_pointer: false },
                ],
            },
        ],
        enums: &[
            ApiEnumContract { name: "Enum", ty: Some("quint8"), values: &["StartFailed", "TryAuthFailed", "InternalError"] },
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Services.Pam",
        name: "PamResult",
        internal_name: "PamResult",
        kind: "cpp",
        source: "Services/Pam/quickshell-service-pam.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: true,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Services.Pam/PamResult 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
        ],
        signals: &[
        ],
        methods: &[
            ApiMethodContract {
                name: "toString",
                return_type: Some("QString"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "value", ty: Some("PamResult::Enum"), is_list: false, is_pointer: false },
                ],
            },
        ],
        enums: &[
            ApiEnumContract { name: "Enum", ty: Some("quint8"), values: &["Success", "Failed", "Error", "MaxTries"] },
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Services.Pipewire",
        name: "Pipewire",
        internal_name: "qs::service::pipewire::Pipewire",
        kind: "cpp",
        source: "Services/Pipewire/quickshell-service-pipewire.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: true,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Services.Pipewire/Pipewire 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "defaultAudioSink", ty: Some("qs::service::pipewire::PwNodeIface"), is_list: false, is_readonly: true, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("defaultAudioSinkChanged"), read: Some("defaultAudioSink"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "defaultAudioSource", ty: Some("qs::service::pipewire::PwNodeIface"), is_list: false, is_readonly: true, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("defaultAudioSourceChanged"), read: Some("defaultAudioSource"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "linkGroups", ty: Some("UntypedObjectModel"), is_list: false, is_readonly: true, is_pointer: true, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("linkGroups"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "links", ty: Some("UntypedObjectModel"), is_list: false, is_readonly: true, is_pointer: true, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("links"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "nodes", ty: Some("UntypedObjectModel"), is_list: false, is_readonly: true, is_pointer: true, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("nodes"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "preferredDefaultAudioSink", ty: Some("qs::service::pipewire::PwNodeIface"), is_list: false, is_readonly: false, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("defaultConfiguredAudioSinkChanged"), read: Some("defaultConfiguredAudioSink"), write: Some("setDefaultConfiguredAudioSink"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "preferredDefaultAudioSource", ty: Some("qs::service::pipewire::PwNodeIface"), is_list: false, is_readonly: false, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("defaultConfiguredAudioSourceChanged"), read: Some("defaultConfiguredAudioSource"), write: Some("setDefaultConfiguredAudioSource"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "ready", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("readyChanged"), read: Some("isReady"), write: None, reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "defaultAudioSinkChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "defaultAudioSourceChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "defaultConfiguredAudioSinkChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "defaultConfiguredAudioSourceChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "readyChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "onLinkAdded",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "link", ty: Some("PwLink"), is_list: false, is_pointer: true },
                ],
            },
            ApiMethodContract {
                name: "onLinkGroupAdded",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "group", ty: Some("PwLinkGroup"), is_list: false, is_pointer: true },
                ],
            },
            ApiMethodContract {
                name: "onLinkGroupRemoved",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "object", ty: Some("QObject"), is_list: false, is_pointer: true },
                ],
            },
            ApiMethodContract {
                name: "onLinkRemoved",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "object", ty: Some("QObject"), is_list: false, is_pointer: true },
                ],
            },
            ApiMethodContract {
                name: "onNodeAdded",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "node", ty: Some("PwNode"), is_list: false, is_pointer: true },
                ],
            },
            ApiMethodContract {
                name: "onNodeRemoved",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "object", ty: Some("QObject"), is_list: false, is_pointer: true },
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Services.Pipewire",
        name: "PwAudioChannel",
        internal_name: "qs::service::pipewire::PwAudioChannel",
        kind: "cpp",
        source: "Services/Pipewire/quickshell-service-pipewire.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: true,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Services.Pipewire/PwAudioChannel 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
        ],
        signals: &[
        ],
        methods: &[
            ApiMethodContract {
                name: "toString",
                return_type: Some("QString"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "value", ty: Some("qs::service::pipewire::PwAudioChannel::Enum"), is_list: false, is_pointer: false },
                ],
            },
        ],
        enums: &[
            ApiEnumContract { name: "Enum", ty: None, values: &["Unknown", "NA", "Mono", "FrontCenter", "FrontLeft", "FrontRight", "FrontLeftCenter", "FrontRightCenter", "FrontLeftWide", "FrontRightWide", "FrontCenterHigh", "FrontLeftHigh", "FrontRightHigh", "LowFrequencyEffects", "LowFrequencyEffects2", "LowFrequencyEffectsLeft", "LowFrequencyEffectsRight", "SideLeft", "SideRight", "RearCenter", "RearLeft", "RearRight", "RearLeftCenter", "RearRightCenter", "TopCenter", "TopFrontCenter", "TopFrontLeft", "TopFrontRight", "TopFrontLeftCenter", "TopFrontRightCenter", "TopSideLeft", "TopSideRight", "TopRearCenter", "TopRearLeft", "TopRearRight", "BottomCenter", "BottomLeftCenter", "BottomRightCenter", "AuxRangeStart", "AuxRangeEnd", "CustomRangeStart"] },
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Services.Pipewire",
        name: "PwLink",
        internal_name: "qs::service::pipewire::PwLinkIface",
        kind: "cpp",
        source: "Services/Pipewire/quickshell-service-pipewire.qmltypes",
        prototype: Some("qs::service::pipewire::PwObjectIface"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Services.Pipewire/PwLink 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "id", ty: Some("uint"), is_list: false, is_readonly: true, is_pointer: false, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("id"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "source", ty: Some("qs::service::pipewire::PwNodeIface"), is_list: false, is_readonly: true, is_pointer: true, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("source"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "state", ty: Some("PwLinkState::Enum"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("stateChanged"), read: Some("state"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "target", ty: Some("qs::service::pipewire::PwNodeIface"), is_list: false, is_readonly: true, is_pointer: true, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("target"), write: None, reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "stateChanged",
                params: &[
                ],
            },
        ],
        methods: &[
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Services.Pipewire",
        name: "PwLinkGroup",
        internal_name: "qs::service::pipewire::PwLinkGroupIface",
        kind: "cpp",
        source: "Services/Pipewire/quickshell-service-pipewire.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Services.Pipewire/PwLinkGroup 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "source", ty: Some("qs::service::pipewire::PwNodeIface"), is_list: false, is_readonly: true, is_pointer: true, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("source"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "state", ty: Some("qs::service::pipewire::PwLinkState::Enum"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("stateChanged"), read: Some("state"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "target", ty: Some("qs::service::pipewire::PwNodeIface"), is_list: false, is_readonly: true, is_pointer: true, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("target"), write: None, reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "stateChanged",
                params: &[
                ],
            },
        ],
        methods: &[
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Services.Pipewire",
        name: "PwLinkState",
        internal_name: "qs::service::pipewire::PwLinkState",
        kind: "cpp",
        source: "Services/Pipewire/quickshell-service-pipewire.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: true,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Services.Pipewire/PwLinkState 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
        ],
        signals: &[
        ],
        methods: &[
            ApiMethodContract {
                name: "toString",
                return_type: Some("QString"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "value", ty: Some("qs::service::pipewire::PwLinkState::Enum"), is_list: false, is_pointer: false },
                ],
            },
        ],
        enums: &[
            ApiEnumContract { name: "Enum", ty: Some("qint8"), values: &["Error", "Unlinked", "Init", "Negotiating", "Allocating", "Paused", "Active"] },
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Services.Pipewire",
        name: "PwNode",
        internal_name: "qs::service::pipewire::PwNodeIface",
        kind: "cpp",
        source: "Services/Pipewire/quickshell-service-pipewire.qmltypes",
        prototype: Some("qs::service::pipewire::PwObjectIface"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Services.Pipewire/PwNode 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "audio", ty: Some("qs::service::pipewire::PwNodeAudioIface"), is_list: false, is_readonly: true, is_pointer: true, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("audio"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "description", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("description"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "id", ty: Some("uint"), is_list: false, is_readonly: true, is_pointer: false, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("id"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "isSink", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("isSink"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "isStream", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("isStream"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "name", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("name"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "nickname", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("nickname"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "properties", ty: Some("QVariantMap"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("propertiesChanged"), read: Some("properties"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "ready", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("readyChanged"), read: Some("isReady"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "type", ty: Some("qs::service::pipewire::PwNodeType::Flags"), is_list: false, is_readonly: true, is_pointer: false, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("type"), write: None, reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "propertiesChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "readyChanged",
                params: &[
                ],
            },
        ],
        methods: &[
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Services.Pipewire",
        name: "PwNodeAudio",
        internal_name: "qs::service::pipewire::PwNodeAudioIface",
        kind: "cpp",
        source: "Services/Pipewire/quickshell-service-pipewire.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Services.Pipewire/PwNodeAudio 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "channels", ty: Some("qs::service::pipewire::PwAudioChannel::Enum"), is_list: true, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("channelsChanged"), read: Some("channels"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "muted", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("mutedChanged"), read: Some("isMuted"), write: Some("setMuted"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "volume", ty: Some("float"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("volumesChanged"), read: Some("averageVolume"), write: Some("setAverageVolume"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "volumes", ty: Some("float"), is_list: true, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("volumesChanged"), read: Some("volumes"), write: Some("setVolumes"), reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "channelsChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "mutedChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "volumesChanged",
                params: &[
                ],
            },
        ],
        methods: &[
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Services.Pipewire",
        name: "PwNodeLinkTracker",
        internal_name: "qs::service::pipewire::PwNodeLinkTracker",
        kind: "cpp",
        source: "Services/Pipewire/quickshell-service-pipewire.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Services.Pipewire/PwNodeLinkTracker 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "linkGroups", ty: Some("qs::service::pipewire::PwLinkGroupIface"), is_list: true, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("linkGroupsChanged"), read: Some("linkGroups"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "node", ty: Some("qs::service::pipewire::PwNodeIface"), is_list: false, is_readonly: false, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("nodeChanged"), read: Some("node"), write: Some("setNode"), reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "linkGroupsChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "nodeChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "onLinkGroupCreated",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "linkGroup", ty: Some("PwLinkGroup"), is_list: false, is_pointer: true },
                ],
            },
            ApiMethodContract {
                name: "onLinkGroupDestroyed",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "object", ty: Some("QObject"), is_list: false, is_pointer: true },
                ],
            },
            ApiMethodContract {
                name: "onNodeDestroyed",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Services.Pipewire",
        name: "PwNodePeakMonitor",
        internal_name: "qs::service::pipewire::PwNodePeakMonitor",
        kind: "cpp",
        source: "Services/Pipewire/quickshell-service-pipewire.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Services.Pipewire/PwNodePeakMonitor 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "channels", ty: Some("qs::service::pipewire::PwAudioChannel::Enum"), is_list: true, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("channelsChanged"), read: Some("channels"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "enabled", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("enabledChanged"), read: Some("isEnabled"), write: Some("setEnabled"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "node", ty: Some("qs::service::pipewire::PwNodeIface"), is_list: false, is_readonly: false, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("nodeChanged"), read: Some("node"), write: Some("setNode"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "peak", ty: Some("float"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("peakChanged"), read: Some("peak"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "peaks", ty: Some("float"), is_list: true, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("peaksChanged"), read: Some("peaks"), write: None, reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "channelsChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "enabledChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "nodeChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "peakChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "peaksChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "onNodeDestroyed",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Services.Pipewire",
        name: "PwNodeType",
        internal_name: "qs::service::pipewire::PwNodeType",
        kind: "cpp",
        source: "Services/Pipewire/quickshell-service-pipewire.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: true,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Services.Pipewire/PwNodeType 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
        ],
        signals: &[
        ],
        methods: &[
            ApiMethodContract {
                name: "toString",
                return_type: Some("QString"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "type", ty: Some("qs::service::pipewire::PwNodeType::Flags"), is_list: false, is_pointer: false },
                ],
            },
        ],
        enums: &[
            ApiEnumContract { name: "Flag", ty: Some("quint8"), values: &["Untracked", "Audio", "Video", "Stream", "Source", "Sink", "AudioSink", "AudioSource", "AudioDuplex", "AudioOutStream", "AudioInStream", "VideoSource", "VideoSink"] },
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Services.Pipewire",
        name: "PwObjectTracker",
        internal_name: "qs::service::pipewire::PwObjectTracker",
        kind: "cpp",
        source: "Services/Pipewire/quickshell-service-pipewire.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Services.Pipewire/PwObjectTracker 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "objects", ty: Some("QObjectList"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("objectsChanged"), read: Some("objects"), write: Some("setObjects"), reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "objectsChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "objectDestroyed",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "object", ty: Some("QObject"), is_list: false, is_pointer: true },
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Services.Polkit",
        name: "AuthFlow",
        internal_name: "qs::service::polkit::AuthFlow",
        kind: "cpp",
        source: "Services/Polkit/quickshell-service-polkit.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Services.Polkit/AuthFlow 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "actionId", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("actionId"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "cookie", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("cookie"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "failed", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("failedChanged"), read: Some("default"), write: None, reset: None, bindable: Some("failed"), default: None },
            ApiPropertyContract { name: "iconName", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("iconName"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "identities", ty: Some("QList<Identity*>"), is_list: false, is_readonly: true, is_pointer: false, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("identities"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "inputPrompt", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("inputPromptChanged"), read: Some("default"), write: None, reset: None, bindable: Some("inputPrompt"), default: None },
            ApiPropertyContract { name: "isCancelled", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("isCancelledChanged"), read: Some("default"), write: None, reset: None, bindable: Some("isCancelled"), default: None },
            ApiPropertyContract { name: "isCompleted", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("isCompletedChanged"), read: Some("default"), write: None, reset: None, bindable: Some("isCompleted"), default: None },
            ApiPropertyContract { name: "isResponseRequired", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("isResponseRequiredChanged"), read: Some("default"), write: None, reset: None, bindable: Some("isResponseRequired"), default: None },
            ApiPropertyContract { name: "isSuccessful", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("isSuccessfulChanged"), read: Some("default"), write: None, reset: None, bindable: Some("isSuccessful"), default: None },
            ApiPropertyContract { name: "message", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("message"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "responseVisible", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("responseVisibleChanged"), read: Some("default"), write: None, reset: None, bindable: Some("responseVisible"), default: None },
            ApiPropertyContract { name: "selectedIdentity", ty: Some("Identity"), is_list: false, is_readonly: false, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("selectedIdentityChanged"), read: Some("default"), write: Some("setSelectedIdentity"), reset: None, bindable: Some("selectedIdentity"), default: None },
            ApiPropertyContract { name: "supplementaryIsError", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("supplementaryIsErrorChanged"), read: Some("default"), write: None, reset: None, bindable: Some("supplementaryIsError"), default: None },
            ApiPropertyContract { name: "supplementaryMessage", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("supplementaryMessageChanged"), read: Some("default"), write: None, reset: None, bindable: Some("supplementaryMessage"), default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "authenticationFailed",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "authenticationRequestCancelled",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "authenticationSucceeded",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "failedChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "inputPromptChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "isCancelledChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "isCompletedChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "isResponseRequiredChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "isSuccessfulChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "responseVisibleChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "selectedIdentityChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "supplementaryIsErrorChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "supplementaryMessageChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "cancelAuthenticationRequest",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "completed",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "gainedAuthorization", ty: Some("bool"), is_list: false, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "request",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "message", ty: Some("QString"), is_list: false, is_pointer: false },
                    ApiParamContract { name: "echo", ty: Some("bool"), is_list: false, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "showError",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "message", ty: Some("QString"), is_list: false, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "showInfo",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "message", ty: Some("QString"), is_list: false, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "submit",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "value", ty: Some("QString"), is_list: false, is_pointer: false },
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Services.Polkit",
        name: "PolkitAgent",
        internal_name: "qs::service::polkit::PolkitAgent",
        kind: "cpp",
        source: "Services/Polkit/quickshell-service-polkit.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Services.Polkit/PolkitAgent 0.0"],
        export_revisions: &[0],
        interfaces: &["QQmlParserStatus"],
        properties: &[
            ApiPropertyContract { name: "flow", ty: Some("AuthFlow"), is_list: false, is_readonly: true, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("flowChanged"), read: Some("default"), write: None, reset: None, bindable: Some("flow"), default: None },
            ApiPropertyContract { name: "isActive", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("isActiveChanged"), read: Some("default"), write: None, reset: None, bindable: Some("isActive"), default: None },
            ApiPropertyContract { name: "isRegistered", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("isRegisteredChanged"), read: Some("default"), write: None, reset: None, bindable: Some("isRegistered"), default: None },
            ApiPropertyContract { name: "path", ty: Some("QString"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: None, read: Some("path"), write: Some("setPath"), reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "authenticationRequestStarted",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "flowChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "isActiveChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "isRegisteredChanged",
                params: &[
                ],
            },
        ],
        methods: &[
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Services.SystemTray",
        name: "Category",
        internal_name: "qs::service::sni::Category",
        kind: "cpp",
        source: "Services/SystemTray/quickshell-service-statusnotifier.qmltypes",
        prototype: None,
        access_semantics: Some("none"),
        creatable: false,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Services.SystemTray/Category 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
        ],
        signals: &[
        ],
        methods: &[
        ],
        enums: &[
            ApiEnumContract { name: "Enum", ty: Some("quint8"), values: &["Hardware", "SystemServices", "ApplicationStatus", "Communications"] },
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Services.SystemTray",
        name: "Status",
        internal_name: "qs::service::sni::Status",
        kind: "cpp",
        source: "Services/SystemTray/quickshell-service-statusnotifier.qmltypes",
        prototype: None,
        access_semantics: Some("none"),
        creatable: false,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Services.SystemTray/Status 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
        ],
        signals: &[
        ],
        methods: &[
        ],
        enums: &[
            ApiEnumContract { name: "Enum", ty: Some("quint8"), values: &["Passive", "Active", "NeedsAttention"] },
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Services.SystemTray",
        name: "SystemTray",
        internal_name: "SystemTray",
        kind: "cpp",
        source: "Services/SystemTray/quickshell-service-statusnotifier.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: true,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Services.SystemTray/SystemTray 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "items", ty: Some("UntypedObjectModel"), is_list: false, is_readonly: true, is_pointer: true, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("items"), write: None, reset: None, bindable: None, default: None },
        ],
        signals: &[
        ],
        methods: &[
            ApiMethodContract {
                name: "onItemRegistered",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "item", ty: Some("qs::service::sni::StatusNotifierItem"), is_list: false, is_pointer: true },
                ],
            },
            ApiMethodContract {
                name: "onItemUnregistered",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "item", ty: Some("qs::service::sni::StatusNotifierItem"), is_list: false, is_pointer: true },
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Services.SystemTray",
        name: "SystemTrayItem",
        internal_name: "qs::service::sni::StatusNotifierItem",
        kind: "cpp",
        source: "Services/SystemTray/quickshell-service-statusnotifier.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Services.SystemTray/SystemTrayItem 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "category", ty: Some("qs::service::sni::Category::Enum"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("categoryChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableCategory"), default: None },
            ApiPropertyContract { name: "hasMenu", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("hasMenuChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableHasMenu"), default: None },
            ApiPropertyContract { name: "icon", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("iconChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableIcon"), default: None },
            ApiPropertyContract { name: "id", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("idChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableId"), default: None },
            ApiPropertyContract { name: "menu", ty: Some("qs::dbus::dbusmenu::DBusMenuHandle"), is_list: false, is_readonly: true, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("hasMenuChanged"), read: Some("menuHandle"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "onlyMenu", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("onlyMenuChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableOnlyMenu"), default: None },
            ApiPropertyContract { name: "status", ty: Some("qs::service::sni::Status::Enum"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("statusChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableStatus"), default: None },
            ApiPropertyContract { name: "title", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("titleChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableTitle"), default: None },
            ApiPropertyContract { name: "tooltipDescription", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("tooltipDescriptionChanged"), read: Some("tooltipDescription"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "tooltipTitle", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("tooltipTitleChanged"), read: Some("tooltipTitle"), write: None, reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "categoryChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "hasMenuChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "iconChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "idChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "onlyMenuChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "ready",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "statusChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "titleChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "tooltipDescriptionChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "tooltipTitleChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "activate",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "display",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "parentWindow", ty: Some("QObject"), is_list: false, is_pointer: true },
                    ApiParamContract { name: "relativeX", ty: Some("int"), is_list: false, is_pointer: false },
                    ApiParamContract { name: "relativeY", ty: Some("int"), is_list: false, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "onGetAllFailed",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: true,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onGetAllFinished",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "scroll",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: true,
                params: &[
                    ApiParamContract { name: "delta", ty: Some("int"), is_list: false, is_pointer: false },
                    ApiParamContract { name: "horizontal", ty: Some("bool"), is_list: false, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "secondaryActivate",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Services.UPower",
        name: "PerformanceDegradationReason",
        internal_name: "qs::service::upower::PerformanceDegradationReason",
        kind: "cpp",
        source: "Services/UPower/quickshell-service-upower.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: true,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Services.UPower/PerformanceDegradationReason 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
        ],
        signals: &[
        ],
        methods: &[
            ApiMethodContract {
                name: "toString",
                return_type: Some("QString"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "reason", ty: Some("qs::service::upower::PerformanceDegradationReason::Enum"), is_list: false, is_pointer: false },
                ],
            },
        ],
        enums: &[
            ApiEnumContract { name: "Enum", ty: Some("quint8"), values: &["None", "LapDetected", "HighTemperature"] },
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Services.UPower",
        name: "PowerProfile",
        internal_name: "qs::service::upower::PowerProfile",
        kind: "cpp",
        source: "Services/UPower/quickshell-service-upower.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: true,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Services.UPower/PowerProfile 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
        ],
        signals: &[
        ],
        methods: &[
            ApiMethodContract {
                name: "toString",
                return_type: Some("QString"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "profile", ty: Some("qs::service::upower::PowerProfile::Enum"), is_list: false, is_pointer: false },
                ],
            },
        ],
        enums: &[
            ApiEnumContract { name: "Enum", ty: Some("quint8"), values: &["PowerSaver", "Balanced", "Performance"] },
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Services.UPower",
        name: "PowerProfiles",
        internal_name: "qs::service::upower::PowerProfilesQml",
        kind: "cpp",
        source: "Services/UPower/quickshell-service-upower.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: true,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Services.UPower/PowerProfiles 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "degradationReason", ty: Some("qs::service::upower::PerformanceDegradationReason::Enum"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("degradationReasonChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableDegradationReason"), default: None },
            ApiPropertyContract { name: "hasPerformanceProfile", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("hasPerformanceProfileChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableHasPerformanceProfile"), default: None },
            ApiPropertyContract { name: "holds", ty: Some("qs::service::upower::PowerProfileHold"), is_list: true, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("holdsChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableHolds"), default: None },
            ApiPropertyContract { name: "profile", ty: Some("qs::service::upower::PowerProfile::Enum"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("profileChanged"), read: Some("default"), write: Some("setProfile"), reset: None, bindable: Some("bindableProfile"), default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "degradationReasonChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "hasPerformanceProfileChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "holdsChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "profileChanged",
                params: &[
                ],
            },
        ],
        methods: &[
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Services.UPower",
        name: "UPower",
        internal_name: "qs::service::upower::UPowerQml",
        kind: "cpp",
        source: "Services/UPower/quickshell-service-upower.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: true,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Services.UPower/UPower 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "devices", ty: Some("UntypedObjectModel"), is_list: false, is_readonly: true, is_pointer: true, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("devices"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "displayDevice", ty: Some("qs::service::upower::UPowerDevice"), is_list: false, is_readonly: true, is_pointer: true, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("displayDevice"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "onBattery", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("onBatteryChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableOnBattery"), default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "onBatteryChanged",
                params: &[
                ],
            },
        ],
        methods: &[
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Services.UPower",
        name: "UPowerDevice",
        internal_name: "qs::service::upower::UPowerDevice",
        kind: "cpp",
        source: "Services/UPower/quickshell-service-upower.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Services.UPower/UPowerDevice 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "changeRate", ty: Some("double"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("changeRateChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableChangeRate"), default: None },
            ApiPropertyContract { name: "energy", ty: Some("double"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("energyChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableEnergy"), default: None },
            ApiPropertyContract { name: "energyCapacity", ty: Some("double"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("energyCapacityChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableEnergyCapacity"), default: None },
            ApiPropertyContract { name: "healthPercentage", ty: Some("double"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("healthPercentageChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableHealthPercentage"), default: None },
            ApiPropertyContract { name: "healthSupported", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("healthSupportedChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableHealthSupported"), default: None },
            ApiPropertyContract { name: "iconName", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("iconNameChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableIconName"), default: None },
            ApiPropertyContract { name: "isLaptopBattery", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("isLaptopBatteryChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableIsLaptopBattery"), default: None },
            ApiPropertyContract { name: "isPresent", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("isPresentChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableIsPresent"), default: None },
            ApiPropertyContract { name: "model", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("modelChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableModel"), default: None },
            ApiPropertyContract { name: "nativePath", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("nativePathChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableNativePath"), default: None },
            ApiPropertyContract { name: "percentage", ty: Some("double"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("percentageChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindablePercentage"), default: None },
            ApiPropertyContract { name: "powerSupply", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("powerSupplyChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindablePowerSupply"), default: None },
            ApiPropertyContract { name: "ready", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("readyChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableReady"), default: None },
            ApiPropertyContract { name: "state", ty: Some("qs::service::upower::UPowerDeviceState::Enum"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("stateChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableState"), default: None },
            ApiPropertyContract { name: "timeToEmpty", ty: Some("double"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("timeToEmptyChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableTimeToEmpty"), default: None },
            ApiPropertyContract { name: "timeToFull", ty: Some("double"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("timeToFullChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableTimeToFull"), default: None },
            ApiPropertyContract { name: "type", ty: Some("qs::service::upower::UPowerDeviceType::Enum"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("typeChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableType"), default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "changeRateChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "energyCapacityChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "energyChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "healthPercentageChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "healthSupportedChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "iconNameChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "isLaptopBatteryChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "isPresentChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "modelChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "nativePathChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "percentageChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "powerSupplyChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "readyChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "stateChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "timeToEmptyChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "timeToFullChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "typeChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "onGetAllFinished",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Services.UPower",
        name: "UPowerDeviceState",
        internal_name: "qs::service::upower::UPowerDeviceState",
        kind: "cpp",
        source: "Services/UPower/quickshell-service-upower.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: true,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Services.UPower/UPowerDeviceState 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
        ],
        signals: &[
        ],
        methods: &[
            ApiMethodContract {
                name: "toString",
                return_type: Some("QString"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "status", ty: Some("qs::service::upower::UPowerDeviceState::Enum"), is_list: false, is_pointer: false },
                ],
            },
        ],
        enums: &[
            ApiEnumContract { name: "Enum", ty: Some("quint8"), values: &["Unknown", "Charging", "Discharging", "Empty", "FullyCharged", "PendingCharge", "PendingDischarge"] },
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Services.UPower",
        name: "UPowerDeviceType",
        internal_name: "qs::service::upower::UPowerDeviceType",
        kind: "cpp",
        source: "Services/UPower/quickshell-service-upower.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: true,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Services.UPower/UPowerDeviceType 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
        ],
        signals: &[
        ],
        methods: &[
            ApiMethodContract {
                name: "toString",
                return_type: Some("QString"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "type", ty: Some("qs::service::upower::UPowerDeviceType::Enum"), is_list: false, is_pointer: false },
                ],
            },
        ],
        enums: &[
            ApiEnumContract { name: "Enum", ty: Some("quint8"), values: &["Unknown", "LinePower", "Battery", "Ups", "Monitor", "Mouse", "Keyboard", "Pda", "Phone", "MediaPlayer", "Tablet", "Computer", "GamingInput", "Pen", "Touchpad", "Modem", "Network", "Headset", "Speakers", "Headphones", "Video", "OtherAudio", "RemoteControl", "Printer", "Scanner", "Camera", "Wearable", "Toy", "BluetoothGeneric"] },
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Services.UPower",
        name: "powerProfileHold",
        internal_name: "qs::service::upower::PowerProfileHold",
        kind: "cpp",
        source: "Services/UPower/quickshell-service-upower.qmltypes",
        prototype: None,
        access_semantics: Some("value"),
        creatable: false,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Services.UPower/powerProfileHold 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "applicationId", ty: Some("QString"), is_list: false, is_readonly: false, is_pointer: false, is_constant: true, is_alias: false, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "profile", ty: Some("qs::service::upower::PowerProfile::Enum"), is_list: false, is_readonly: false, is_pointer: false, is_constant: true, is_alias: false, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "reason", ty: Some("QString"), is_list: false, is_readonly: false, is_pointer: false, is_constant: true, is_alias: false, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: None },
        ],
        signals: &[
        ],
        methods: &[
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Wayland",
        name: "WlSessionLock",
        internal_name: "WlSessionLock",
        kind: "cpp",
        source: "Wayland/quickshell-wayland.qmltypes",
        prototype: Some("Reloadable"),
        access_semantics: Some("reference"),
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: Some("surface"),
        exports: &["Quickshell.Wayland/WlSessionLock 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "locked", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("lockStateChanged"), read: Some("isLocked"), write: Some("setLocked"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "secure", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("secureStateChanged"), read: Some("isSecure"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "surface", ty: Some("QQmlComponent"), is_list: false, is_readonly: false, is_pointer: true, is_constant: false, is_alias: false, is_default: true, notify: Some("surfaceComponentChanged"), read: Some("surfaceComponent"), write: Some("setSurfaceComponent"), reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "lockStateChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "secureStateChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "surfaceComponentChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "onScreensChanged",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "unlock",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Wayland",
        name: "WlSessionLockSurface",
        internal_name: "WlSessionLockSurface",
        kind: "cpp",
        source: "Wayland/quickshell-wayland.qmltypes",
        prototype: Some("Reloadable"),
        access_semantics: Some("reference"),
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: Some("data"),
        exports: &["Quickshell.Wayland/WlSessionLockSurface 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "color", ty: Some("QColor"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("colorChanged"), read: Some("color"), write: Some("setColor"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "contentItem", ty: Some("QQuickItem"), is_list: false, is_readonly: true, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: None, read: Some("contentItem"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "data", ty: Some("QObject"), is_list: true, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: true, notify: None, read: Some("data"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "height", ty: Some("int"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("heightChanged"), read: Some("height"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "screen", ty: Some("QuickshellScreenInfo"), is_list: false, is_readonly: true, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("screenChanged"), read: Some("screen"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "visible", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("visibleChanged"), read: Some("isVisible"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "width", ty: Some("int"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("widthChanged"), read: Some("width"), write: None, reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "colorChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "heightChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "screenChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "visibleChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "widthChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "onHeightChanged",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onScreenDestroyed",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onWidthChanged",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Wayland._BackgroundEffect",
        name: "BackgroundEffect",
        internal_name: "qs::wayland::background_effect::BackgroundEffect",
        kind: "cpp",
        source: "Wayland/_BackgroundEffect/quickshell-wayland-background-effect.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: false,
        attached_type: Some("qs::wayland::background_effect::BackgroundEffect"),
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Wayland._BackgroundEffect/BackgroundEffect 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "blurRegion", ty: Some("PendingRegion"), is_list: false, is_readonly: false, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("blurRegionChanged"), read: Some("blurRegion"), write: Some("setBlurRegion"), reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "blurRegionChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "onBlurRegionDestroyed",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onProxyWindowDestroyed",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onWaylandSurfaceCreated",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onWaylandSurfaceDestroyed",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onWaylandWindowDestroyed",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onWindowConnected",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onWindowPolished",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onWindowVisibleChanged",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "updateBlurRegion",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Wayland._IdleInhibitor",
        name: "IdleInhibitor",
        internal_name: "qs::wayland::idle_inhibit::IdleInhibitor",
        kind: "cpp",
        source: "Wayland/_IdleInhibitor/quickshell-wayland-idle-inhibit.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Wayland._IdleInhibitor/IdleInhibitor 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "enabled", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("enabledChanged"), read: Some("default"), write: Some("default"), reset: None, bindable: Some("bindableEnabled"), default: None },
            ApiPropertyContract { name: "window", ty: Some("QObject"), is_list: false, is_readonly: false, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("windowChanged"), read: Some("window"), write: Some("setWindow"), reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "enabledChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "windowChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "onWaylandSurfaceCreated",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onWaylandSurfaceDestroyed",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onWaylandWindowDestroyed",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onWindowDestroyed",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onWindowVisibilityChanged",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Wayland._IdleNotify",
        name: "IdleMonitor",
        internal_name: "qs::wayland::idle_notify::IdleMonitor",
        kind: "cpp",
        source: "Wayland/_IdleNotify/quickshell-wayland-idle-notify.qmltypes",
        prototype: Some("PostReloadHook"),
        access_semantics: Some("reference"),
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Wayland._IdleNotify/IdleMonitor 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "enabled", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("enabledChanged"), read: Some("isEnabled"), write: Some("setEnabled"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "isIdle", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("isIdleChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableIsIdle"), default: None },
            ApiPropertyContract { name: "respectInhibitors", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("respectInhibitorsChanged"), read: Some("default"), write: Some("default"), reset: None, bindable: Some("bindableRespectInhibitors"), default: None },
            ApiPropertyContract { name: "timeout", ty: Some("double"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("timeoutChanged"), read: Some("default"), write: Some("default"), reset: None, bindable: Some("bindableTimeout"), default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "enabledChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "isIdleChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "respectInhibitorsChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "timeoutChanged",
                params: &[
                ],
            },
        ],
        methods: &[
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Wayland._Screencopy",
        name: "ScreencopyView",
        internal_name: "qs::wayland::screencopy::ScreencopyView",
        kind: "cpp",
        source: "Wayland/_Screencopy/quickshell-wayland-screencopy.qmltypes",
        prototype: Some("QQuickItem"),
        access_semantics: Some("reference"),
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: Some("parent"),
        default_property: Some("data"),
        exports: &["Quickshell.Wayland._Screencopy/ScreencopyView 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "captureSource", ty: Some("QObject"), is_list: false, is_readonly: false, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("captureSourceChanged"), read: Some("captureSource"), write: Some("setCaptureSource"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "constraintSize", ty: Some("QSizeF"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("constraintSizeChanged"), read: Some("default"), write: Some("default"), reset: None, bindable: Some("bindableConstraintSize"), default: None },
            ApiPropertyContract { name: "hasContent", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("hasContentChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableHasContent"), default: None },
            ApiPropertyContract { name: "live", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("liveChanged"), read: Some("live"), write: Some("setLive"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "paintCursor", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("paintCursorsChanged"), read: Some("paintCursors"), write: Some("setPaintCursors"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "sourceSize", ty: Some("QSize"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("sourceSizeChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableSourceSize"), default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "captureSourceChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "constraintSizeChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "hasContentChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "liveChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "paintCursorsChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "sourceSizeChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "stopped",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "captureFrame",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "destroyContextWithUpdate",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onBuffersReady",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onCaptureSourceDestroyed",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onFrameCaptured",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Wayland._ShortcutsInhibitor",
        name: "ShortcutInhibitor",
        internal_name: "qs::wayland::shortcuts_inhibit::ShortcutInhibitor",
        kind: "cpp",
        source: "Wayland/_ShortcutsInhibitor/quickshell-wayland-shortcuts-inhibit.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Wayland._ShortcutsInhibitor/ShortcutInhibitor 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "active", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("activeChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableActive"), default: None },
            ApiPropertyContract { name: "enabled", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("enabledChanged"), read: Some("default"), write: Some("default"), reset: None, bindable: Some("bindableEnabled"), default: None },
            ApiPropertyContract { name: "window", ty: Some("QObject"), is_list: false, is_readonly: false, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("windowChanged"), read: Some("default"), write: Some("default"), reset: None, bindable: Some("bindableWindow"), default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "activeChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "cancelled",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "enabledChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "windowChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "onInhibitorActiveChanged",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onWaylandSurfaceCreated",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onWaylandSurfaceDestroyed",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onWaylandWindowDestroyed",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onWindowDestroyed",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onWindowVisibilityChanged",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Wayland._ToplevelManagement",
        name: "Toplevel",
        internal_name: "qs::wayland::toplevel_management::Toplevel",
        kind: "cpp",
        source: "Wayland/_ToplevelManagement/quickshell-wayland-toplevel-management.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Wayland._ToplevelManagement/Toplevel 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "activated", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("activatedChanged"), read: Some("activated"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "appId", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("appIdChanged"), read: Some("appId"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "fullscreen", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("fullscreenChanged"), read: Some("fullscreen"), write: Some("setFullscreen"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "maximized", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("maximizedChanged"), read: Some("maximized"), write: Some("setMaximized"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "minimized", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("minimizedChanged"), read: Some("minimized"), write: Some("setMinimized"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "parent", ty: Some("qs::wayland::toplevel_management::Toplevel"), is_list: false, is_readonly: true, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("parentChanged"), read: Some("parent"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "screens", ty: Some("QList<QuickshellScreenInfo*>"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("screensChanged"), read: Some("screens"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "title", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("titleChanged"), read: Some("title"), write: None, reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "activatedChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "appIdChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "closed",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "fullscreenChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "maximizedChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "minimizedChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "parentChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "screensChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "titleChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "activate",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "close",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "fullscreenOn",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "screen", ty: Some("QuickshellScreenInfo"), is_list: false, is_pointer: true },
                ],
            },
            ApiMethodContract {
                name: "onClosed",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onRectangleProxyConnected",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onRectangleProxyDestroyed",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "setRectangle",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "window", ty: Some("QObject"), is_list: false, is_pointer: true },
                    ApiParamContract { name: "rect", ty: Some("QRect"), is_list: false, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "unsetRectangle",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Wayland._ToplevelManagement",
        name: "ToplevelManager",
        internal_name: "qs::wayland::toplevel_management::ToplevelManagerQml",
        kind: "cpp",
        source: "Wayland/_ToplevelManagement/quickshell-wayland-toplevel-management.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: true,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Wayland._ToplevelManagement/ToplevelManager 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "activeToplevel", ty: Some("qs::wayland::toplevel_management::Toplevel"), is_list: false, is_readonly: true, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("activeToplevelChanged"), read: Some("activeToplevel"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "toplevels", ty: Some("UntypedObjectModel"), is_list: false, is_readonly: true, is_pointer: true, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("toplevels"), write: None, reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "activeToplevelChanged",
                params: &[
                ],
            },
        ],
        methods: &[
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Wayland._WlrLayerShell",
        name: "WlrKeyboardFocus",
        internal_name: "qs::wayland::layershell::WlrKeyboardFocus",
        kind: "cpp",
        source: "Wayland/_WlrLayerShell/quickshell-wayland-layershell.qmltypes",
        prototype: None,
        access_semantics: Some("none"),
        creatable: false,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Wayland._WlrLayerShell/WlrKeyboardFocus 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
        ],
        signals: &[
        ],
        methods: &[
        ],
        enums: &[
            ApiEnumContract { name: "Enum", ty: Some("quint8"), values: &["None", "Exclusive", "OnDemand"] },
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Wayland._WlrLayerShell",
        name: "WlrLayer",
        internal_name: "qs::wayland::layershell::WlrLayer",
        kind: "cpp",
        source: "Wayland/_WlrLayerShell/quickshell-wayland-layershell.qmltypes",
        prototype: None,
        access_semantics: Some("none"),
        creatable: false,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Wayland._WlrLayerShell/WlrLayer 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
        ],
        signals: &[
        ],
        methods: &[
        ],
        enums: &[
            ApiEnumContract { name: "Enum", ty: Some("quint8"), values: &["Background", "Bottom", "Top", "Overlay"] },
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Wayland._WlrLayerShell",
        name: "WlrLayershell",
        internal_name: "qs::wayland::layershell::WlrLayershell",
        kind: "cpp",
        source: "Wayland/_WlrLayerShell/quickshell-wayland-layershell.qmltypes",
        prototype: Some("ProxyWindowBase"),
        access_semantics: Some("reference"),
        creatable: true,
        singleton: false,
        attached_type: Some("qs::wayland::layershell::WlrLayershell"),
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Wayland._WlrLayerShell/WlrLayershell 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "aboveWindows", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("layerChanged"), read: Some("aboveWindows"), write: Some("setAboveWindows"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "anchors", ty: Some("Anchors"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("anchorsChanged"), read: Some("anchors"), write: Some("setAnchors"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "exclusionMode", ty: Some("ExclusionMode::Enum"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("exclusionModeChanged"), read: Some("exclusionMode"), write: Some("setExclusionMode"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "exclusiveZone", ty: Some("int"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("exclusiveZoneChanged"), read: Some("exclusiveZone"), write: Some("setExclusiveZone"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "focusable", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("keyboardFocusChanged"), read: Some("focusable"), write: Some("setFocusable"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "keyboardFocus", ty: Some("qs::wayland::layershell::WlrKeyboardFocus::Enum"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("keyboardFocusChanged"), read: Some("keyboardFocus"), write: Some("setKeyboardFocus"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "layer", ty: Some("qs::wayland::layershell::WlrLayer::Enum"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("layerChanged"), read: Some("layer"), write: Some("setLayer"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "margins", ty: Some("Margins"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("marginsChanged"), read: Some("margins"), write: Some("setMargins"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "namespace", ty: Some("QString"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("namespaceChanged"), read: Some("ns"), write: Some("setNamespace"), reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "anchorsChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "exclusionModeChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "exclusiveZoneChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "keyboardFocusChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "layerChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "marginsChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "namespaceChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "onBridgeDestroyed",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "updateAutoExclusion",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Widgets",
        name: "ClippingRectangle",
        internal_name: "ClippingRectangle",
        kind: "qml",
        source: "Widgets/ClippingRectangle.qml",
        prototype: Some("Item"),
        access_semantics: None,
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: Some("data"),
        exports: &["Quickshell.Widgets/ClippingRectangle 0.0"],
        export_revisions: &[],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "antialiasing", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: true, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("rectangle.antialiasing") },
            ApiPropertyContract { name: "border", ty: Some("clippingRectangleBorder"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "bottomLeftRadius", ty: Some("real"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: true, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("rectangle.bottomLeftRadius") },
            ApiPropertyContract { name: "bottomRightRadius", ty: Some("real"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: true, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("rectangle.bottomRightRadius") },
            ApiPropertyContract { name: "children", ty: Some("list<Item>"), is_list: true, is_readonly: false, is_pointer: false, is_constant: false, is_alias: true, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("contentItem.children") },
            ApiPropertyContract { name: "color", ty: Some("color"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: true, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("shader.backgroundColor") },
            ApiPropertyContract { name: "contentInsideBorder", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("!root.contentUnderBorder") },
            ApiPropertyContract { name: "contentItem", ty: Some("alias"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: true, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("contentItem") },
            ApiPropertyContract { name: "contentUnderBorder", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("false") },
            ApiPropertyContract { name: "data", ty: Some("list<QtObject>"), is_list: true, is_readonly: false, is_pointer: false, is_constant: false, is_alias: true, is_default: true, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("contentItem.data") },
            ApiPropertyContract { name: "radius", ty: Some("real"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: true, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("rectangle.radius") },
            ApiPropertyContract { name: "topLeftRadius", ty: Some("real"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: true, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("rectangle.topLeftRadius") },
            ApiPropertyContract { name: "topRightRadius", ty: Some("real"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: true, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("rectangle.topRightRadius") },
        ],
        signals: &[
        ],
        methods: &[
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Widgets",
        name: "ClippingWrapperRectangle",
        internal_name: "ClippingWrapperRectangle",
        kind: "qml",
        source: "Widgets/ClippingWrapperRectangle.qml",
        prototype: Some("ClippingWrapperRectangleInternal"),
        access_semantics: None,
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Widgets/ClippingWrapperRectangle 0.0"],
        export_revisions: &[],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "bottomMargin", ty: Some("real"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: true, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("manager.bottomMargin") },
            ApiPropertyContract { name: "child", ty: Some("alias"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: true, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("manager.child") },
            ApiPropertyContract { name: "extraMargin", ty: Some("real"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: true, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("manager.extraMargin") },
            ApiPropertyContract { name: "implicitHeight", ty: Some("real"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: true, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("manager.implicitHeight") },
            ApiPropertyContract { name: "implicitWidth", ty: Some("real"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: true, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("manager.implicitWidth") },
            ApiPropertyContract { name: "leftMargin", ty: Some("real"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: true, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("manager.leftMargin") },
            ApiPropertyContract { name: "margin", ty: Some("real"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: true, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("manager.margin") },
            ApiPropertyContract { name: "resizeChild", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: true, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("manager.resizeChild") },
            ApiPropertyContract { name: "rightMargin", ty: Some("real"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: true, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("manager.rightMargin") },
            ApiPropertyContract { name: "topMargin", ty: Some("real"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: true, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("manager.topMargin") },
        ],
        signals: &[
        ],
        methods: &[
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Widgets",
        name: "ClippingWrapperRectangleInternal",
        internal_name: "ClippingWrapperRectangleInternal",
        kind: "qml",
        source: "Widgets/ClippingWrapperRectangleInternal.qml",
        prototype: Some("ClippingRectangle"),
        access_semantics: None,
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Widgets/ClippingWrapperRectangleInternal 0.0"],
        export_revisions: &[],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "__implicitHeightInternal", ty: Some("alias"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: true, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("root.implicitHeight") },
            ApiPropertyContract { name: "__implicitWidthInternal", ty: Some("alias"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: true, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("root.implicitWidth") },
        ],
        signals: &[
        ],
        methods: &[
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Widgets",
        name: "IconImage",
        internal_name: "IconImage",
        kind: "qml",
        source: "Widgets/IconImage.qml",
        prototype: Some("Item"),
        access_semantics: None,
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Widgets/IconImage 0.0"],
        export_revisions: &[],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "actualSize", ty: Some("real"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("Math.min(root.width, root.height)") },
            ApiPropertyContract { name: "asynchronous", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: true, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("image.asynchronous") },
            ApiPropertyContract { name: "backer", ty: Some("Image"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: true, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("image") },
            ApiPropertyContract { name: "implicitSize", ty: Some("real"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("0") },
            ApiPropertyContract { name: "mipmap", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: true, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("image.mipmap") },
            ApiPropertyContract { name: "source", ty: Some("string"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: true, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("image.source") },
            ApiPropertyContract { name: "status", ty: Some("alias"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: true, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("image.status") },
        ],
        signals: &[
        ],
        methods: &[
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Widgets",
        name: "MarginWrapperManager",
        internal_name: "qs::widgets::MarginWrapperManager",
        kind: "cpp",
        source: "Widgets/quickshell-widgets.qmltypes",
        prototype: Some("qs::widgets::WrapperManager"),
        access_semantics: Some("reference"),
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Widgets/MarginWrapperManager 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "bottomMargin", ty: Some("double"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("bottomMarginChanged"), read: Some("bottomMargin"), write: Some("setBottomMargin"), reset: Some("resetBottomMargin"), bindable: None, default: None },
            ApiPropertyContract { name: "extraMargin", ty: Some("double"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("baseMarginChanged"), read: Some("default"), write: Some("default"), reset: None, bindable: Some("bindableExtraMargin"), default: None },
            ApiPropertyContract { name: "implicitHeight", ty: Some("double"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("implicitHeightChanged"), read: Some("implicitHeight"), write: Some("setImplicitHeight"), reset: Some("resetImplicitHeight"), bindable: None, default: None },
            ApiPropertyContract { name: "implicitWidth", ty: Some("double"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("implicitWidthChanged"), read: Some("implicitWidth"), write: Some("setImplicitWidth"), reset: Some("resetImplicitWidth"), bindable: None, default: None },
            ApiPropertyContract { name: "leftMargin", ty: Some("double"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("leftMarginChanged"), read: Some("leftMargin"), write: Some("setLeftMargin"), reset: Some("resetLeftMargin"), bindable: None, default: None },
            ApiPropertyContract { name: "margin", ty: Some("double"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("marginChanged"), read: Some("default"), write: Some("default"), reset: None, bindable: Some("bindableMargin"), default: None },
            ApiPropertyContract { name: "resizeChild", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("resizeChildChanged"), read: Some("default"), write: Some("default"), reset: None, bindable: Some("bindableResizeChild"), default: None },
            ApiPropertyContract { name: "rightMargin", ty: Some("double"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("rightMarginChanged"), read: Some("rightMargin"), write: Some("setRightMargin"), reset: Some("resetRightMargin"), bindable: None, default: None },
            ApiPropertyContract { name: "topMargin", ty: Some("double"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("topMarginChanged"), read: Some("topMargin"), write: Some("setTopMargin"), reset: Some("resetTopMargin"), bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "baseMarginChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "bottomMarginChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "implicitHeightChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "implicitWidthChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "leftMarginChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "marginChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "resizeChildChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "rightMarginChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "topMarginChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "onChildImplicitHeightChanged",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onChildImplicitWidthChanged",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "setWrapperImplicitHeight",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "setWrapperImplicitWidth",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Widgets",
        name: "WrapperItem",
        internal_name: "WrapperItem",
        kind: "qml",
        source: "Widgets/WrapperItem.qml",
        prototype: Some("Item"),
        access_semantics: None,
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Widgets/WrapperItem 0.0"],
        export_revisions: &[],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "bottomMargin", ty: Some("real"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: true, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("manager.bottomMargin") },
            ApiPropertyContract { name: "child", ty: Some("Item"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: true, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("manager.child") },
            ApiPropertyContract { name: "extraMargin", ty: Some("real"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: true, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("manager.extraMargin") },
            ApiPropertyContract { name: "implicitHeight", ty: Some("real"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: true, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("manager.implicitHeight") },
            ApiPropertyContract { name: "implicitWidth", ty: Some("real"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: true, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("manager.implicitWidth") },
            ApiPropertyContract { name: "leftMargin", ty: Some("real"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: true, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("manager.leftMargin") },
            ApiPropertyContract { name: "margin", ty: Some("real"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: true, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("manager.margin") },
            ApiPropertyContract { name: "resizeChild", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: true, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("manager.resizeChild") },
            ApiPropertyContract { name: "rightMargin", ty: Some("real"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: true, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("manager.rightMargin") },
            ApiPropertyContract { name: "topMargin", ty: Some("real"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: true, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("manager.topMargin") },
        ],
        signals: &[
        ],
        methods: &[
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Widgets",
        name: "WrapperManager",
        internal_name: "qs::widgets::WrapperManager",
        kind: "cpp",
        source: "Widgets/quickshell-widgets.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Widgets/WrapperManager 0.0"],
        export_revisions: &[0],
        interfaces: &["QQmlParserStatus"],
        properties: &[
            ApiPropertyContract { name: "child", ty: Some("QQuickItem"), is_list: false, is_readonly: false, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("childChanged"), read: Some("child"), write: Some("setProspectiveChild"), reset: Some("unsetChild"), bindable: None, default: None },
            ApiPropertyContract { name: "wrapper", ty: Some("QQuickItem"), is_list: false, is_readonly: false, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("wrapperChanged"), read: Some("wrapper"), write: Some("setWrapper"), reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "childChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "initializedChildChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "wrapperChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "onChildDestroyed",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Widgets",
        name: "WrapperMouseArea",
        internal_name: "WrapperMouseArea",
        kind: "qml",
        source: "Widgets/WrapperMouseArea.qml",
        prototype: Some("MouseArea"),
        access_semantics: None,
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Widgets/WrapperMouseArea 0.0"],
        export_revisions: &[],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "bottomMargin", ty: Some("real"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: true, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("manager.bottomMargin") },
            ApiPropertyContract { name: "child", ty: Some("Item"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: true, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("manager.child") },
            ApiPropertyContract { name: "extraMargin", ty: Some("real"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: true, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("manager.extraMargin") },
            ApiPropertyContract { name: "implicitHeight", ty: Some("real"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: true, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("manager.implicitHeight") },
            ApiPropertyContract { name: "implicitWidth", ty: Some("real"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: true, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("manager.implicitWidth") },
            ApiPropertyContract { name: "leftMargin", ty: Some("real"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: true, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("manager.leftMargin") },
            ApiPropertyContract { name: "margin", ty: Some("real"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: true, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("manager.margin") },
            ApiPropertyContract { name: "resizeChild", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: true, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("manager.resizeChild") },
            ApiPropertyContract { name: "rightMargin", ty: Some("real"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: true, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("manager.rightMargin") },
            ApiPropertyContract { name: "topMargin", ty: Some("real"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: true, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("manager.topMargin") },
        ],
        signals: &[
        ],
        methods: &[
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Widgets",
        name: "WrapperRectangle",
        internal_name: "WrapperRectangle",
        kind: "qml",
        source: "Widgets/WrapperRectangle.qml",
        prototype: Some("Rectangle"),
        access_semantics: None,
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Widgets/WrapperRectangle 0.0"],
        export_revisions: &[],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "bottomMargin", ty: Some("real"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: true, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("manager.bottomMargin") },
            ApiPropertyContract { name: "child", ty: Some("alias"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: true, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("manager.child") },
            ApiPropertyContract { name: "contentInsideBorder", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("true") },
            ApiPropertyContract { name: "extraMargin", ty: Some("real"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("0") },
            ApiPropertyContract { name: "implicitHeight", ty: Some("real"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: true, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("manager.implicitHeight") },
            ApiPropertyContract { name: "implicitWidth", ty: Some("real"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: true, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("manager.implicitWidth") },
            ApiPropertyContract { name: "leftMargin", ty: Some("real"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: true, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("manager.leftMargin") },
            ApiPropertyContract { name: "margin", ty: Some("real"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: true, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("manager.margin") },
            ApiPropertyContract { name: "resizeChild", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: true, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("manager.resizeChild") },
            ApiPropertyContract { name: "rightMargin", ty: Some("real"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: true, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("manager.rightMargin") },
            ApiPropertyContract { name: "topMargin", ty: Some("real"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: true, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: Some("manager.topMargin") },
        ],
        signals: &[
        ],
        methods: &[
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.Widgets",
        name: "clippingRectangleBorder",
        internal_name: "ClippingRectangleBorder",
        kind: "cpp",
        source: "Widgets/quickshell-widgets.qmltypes",
        prototype: None,
        access_semantics: Some("value"),
        creatable: false,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.Widgets/clippingRectangleBorder 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "color", ty: Some("QColor"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "pixelAligned", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "width", ty: Some("int"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: None },
        ],
        signals: &[
        ],
        methods: &[
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.WindowManager",
        name: "ScreenProjection",
        internal_name: "qs::wm::ScreenProjection",
        kind: "cpp",
        source: "WindowManager/quickshell-windowmanager.qmltypes",
        prototype: Some("qs::wm::WindowsetProjection"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.WindowManager/ScreenProjection 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
        ],
        signals: &[
        ],
        methods: &[
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.WindowManager",
        name: "WindowManager",
        internal_name: "qs::wm::WindowManagerQml",
        kind: "cpp",
        source: "WindowManager/quickshell-windowmanager.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: true,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.WindowManager/WindowManager 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "windowsetProjections", ty: Some("QList<WindowsetProjection*>"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: None, read: Some("default"), write: None, reset: None, bindable: Some("bindableWindowsetProjections"), default: None },
            ApiPropertyContract { name: "windowsets", ty: Some("QList<Windowset*>"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: None, read: Some("default"), write: None, reset: None, bindable: Some("bindableWindowsets"), default: None },
        ],
        signals: &[
        ],
        methods: &[
            ApiMethodContract {
                name: "screenProjection",
                return_type: Some("ScreenProjection"),
                return_is_list: false,
                return_is_pointer: true,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "screen", ty: Some("QuickshellScreenInfo"), is_list: false, is_pointer: true },
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.WindowManager",
        name: "Windowset",
        internal_name: "qs::wm::Windowset",
        kind: "cpp",
        source: "WindowManager/quickshell-windowmanager.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.WindowManager/Windowset 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "active", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("activeChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableActive"), default: None },
            ApiPropertyContract { name: "canActivate", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("canActivateChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableCanActivate"), default: None },
            ApiPropertyContract { name: "canDeactivate", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("canDeactivateChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableCanDeactivate"), default: None },
            ApiPropertyContract { name: "canRemove", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("canRemoveChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableCanRemove"), default: None },
            ApiPropertyContract { name: "canSetProjection", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("canSetProjectionChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableCanSetProjection"), default: None },
            ApiPropertyContract { name: "coordinates", ty: Some("int"), is_list: true, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("coordinatesChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableCoordinates"), default: None },
            ApiPropertyContract { name: "id", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("idChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableId"), default: None },
            ApiPropertyContract { name: "name", ty: Some("QString"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("nameChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableName"), default: None },
            ApiPropertyContract { name: "projection", ty: Some("WindowsetProjection"), is_list: false, is_readonly: true, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("projectionChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableProjection"), default: None },
            ApiPropertyContract { name: "shouldDisplay", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("shouldDisplayChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableShouldDisplay"), default: None },
            ApiPropertyContract { name: "urgent", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("urgentChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableUrgent"), default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "activeChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "canActivateChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "canDeactivateChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "canRemoveChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "canSetProjectionChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "coordinatesChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "idChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "nameChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "projectionChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "shouldDisplayChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "urgentChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "activate",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "deactivate",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "remove",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "setProjection",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                    ApiParamContract { name: "projection", ty: Some("WindowsetProjection"), is_list: false, is_pointer: true },
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.WindowManager",
        name: "WindowsetProjection",
        internal_name: "qs::wm::WindowsetProjection",
        kind: "cpp",
        source: "WindowManager/quickshell-windowmanager.qmltypes",
        prototype: Some("QObject"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.WindowManager/WindowsetProjection 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "screens", ty: Some("QList<QuickshellScreenInfo*>"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("screensChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableScreens"), default: None },
            ApiPropertyContract { name: "windowsets", ty: Some("QList<Windowset*>"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("windowsetsChanged"), read: Some("default"), write: None, reset: None, bindable: Some("bindableWindowsets"), default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "screensChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "windowsetsChanged",
                params: &[
                ],
            },
        ],
        methods: &[
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell.X11",
        name: "XPanelWindow",
        internal_name: "XPanelWindow",
        kind: "cpp",
        source: "X11/quickshell-x11.qmltypes",
        prototype: Some("ProxyWindowBase"),
        access_semantics: Some("reference"),
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell.X11/XPanelWindow 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "aboveWindows", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("aboveWindowsChanged"), read: Some("aboveWindows"), write: Some("setAboveWindows"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "anchors", ty: Some("Anchors"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("anchorsChanged"), read: Some("anchors"), write: Some("setAnchors"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "exclusionMode", ty: Some("ExclusionMode::Enum"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("exclusionModeChanged"), read: Some("exclusionMode"), write: Some("setExclusionMode"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "exclusiveZone", ty: Some("int"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("exclusiveZoneChanged"), read: Some("exclusiveZone"), write: Some("setExclusiveZone"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "focusable", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("focusableChanged"), read: Some("focusable"), write: Some("setFocusable"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "margins", ty: Some("Margins"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("marginsChanged"), read: Some("margins"), write: Some("setMargins"), reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "aboveWindowsChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "anchorsChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "exclusionModeChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "exclusiveZoneChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "focusableChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "marginsChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "onScreenVirtualGeometryChanged",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "updateDimensionsSlot",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "updatePanelStack",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "xInit",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell._Window",
        name: "ExclusionMode",
        internal_name: "ExclusionMode",
        kind: "cpp",
        source: "_Window/quickshell-window.qmltypes",
        prototype: None,
        access_semantics: Some("none"),
        creatable: false,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell._Window/ExclusionMode 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
        ],
        signals: &[
        ],
        methods: &[
        ],
        enums: &[
            ApiEnumContract { name: "Enum", ty: Some("quint8"), values: &["Normal", "Ignore", "Auto"] },
        ],
    },
    ApiTypeContract {
        module: "Quickshell._Window",
        name: "FloatingWindow",
        internal_name: "FloatingWindowInterface",
        kind: "cpp",
        source: "_Window/quickshell-window.qmltypes",
        prototype: Some("WindowInterface"),
        access_semantics: Some("reference"),
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: Some("data"),
        exports: &["Quickshell._Window/FloatingWindow 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "fullscreen", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("fullscreenChanged"), read: Some("isFullscreen"), write: Some("setFullscreen"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "maximized", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("maximizedChanged"), read: Some("isMaximized"), write: Some("setMaximized"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "maximumSize", ty: Some("QSize"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("maximumSizeChanged"), read: Some("default"), write: Some("default"), reset: None, bindable: Some("bindableMaximumSize"), default: None },
            ApiPropertyContract { name: "minimized", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("minimizedChanged"), read: Some("isMinimized"), write: Some("setMinimized"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "minimumSize", ty: Some("QSize"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("minimumSizeChanged"), read: Some("default"), write: Some("default"), reset: None, bindable: Some("bindableMinimumSize"), default: None },
            ApiPropertyContract { name: "parentWindow", ty: Some("QObject"), is_list: false, is_readonly: false, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("parentWindowChanged"), read: Some("parentWindow"), write: Some("setParentWindow"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "title", ty: Some("QString"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("titleChanged"), read: Some("default"), write: Some("default"), reset: None, bindable: Some("bindableTitle"), default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "fullscreenChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "maximizedChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "maximumSizeChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "minimizedChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "minimumSizeChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "parentWindowChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "titleChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "onWindowConnected",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onWindowStateChanged",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "startSystemMove",
                return_type: Some("bool"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: true,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "startSystemResize",
                return_type: Some("bool"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: true,
                params: &[
                    ApiParamContract { name: "edges", ty: Some("Qt::Edges"), is_list: false, is_pointer: false },
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell._Window",
        name: "PanelWindow",
        internal_name: "PanelWindowInterface",
        kind: "cpp",
        source: "_Window/quickshell-window.qmltypes",
        prototype: Some("WindowInterface"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: Some("data"),
        exports: &["Quickshell._Window/PanelWindow 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "aboveWindows", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("aboveWindowsChanged"), read: Some("aboveWindows"), write: Some("setAboveWindows"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "anchors", ty: Some("Anchors"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("anchorsChanged"), read: Some("anchors"), write: Some("setAnchors"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "exclusionMode", ty: Some("ExclusionMode::Enum"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("exclusionModeChanged"), read: Some("exclusionMode"), write: Some("setExclusionMode"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "exclusiveZone", ty: Some("int"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("exclusiveZoneChanged"), read: Some("exclusiveZone"), write: Some("setExclusiveZone"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "focusable", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("focusableChanged"), read: Some("focusable"), write: Some("setFocusable"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "margins", ty: Some("Margins"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("marginsChanged"), read: Some("margins"), write: Some("setMargins"), reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "aboveWindowsChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "anchorsChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "exclusionModeChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "exclusiveZoneChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "focusableChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "marginsChanged",
                params: &[
                ],
            },
        ],
        methods: &[
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell._Window",
        name: "PopupWindow",
        internal_name: "ProxyPopupWindow",
        kind: "cpp",
        source: "_Window/quickshell-window.qmltypes",
        prototype: Some("ProxyWindowBase"),
        access_semantics: Some("reference"),
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: Some("data"),
        exports: &["Quickshell._Window/PopupWindow 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "anchor", ty: Some("PopupAnchor"), is_list: false, is_readonly: true, is_pointer: true, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("anchor"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "grabFocus", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("grabFocusChanged"), read: Some("default"), write: Some("default"), reset: None, bindable: Some("bindableGrabFocus"), default: None },
            ApiPropertyContract { name: "parentWindow", ty: Some("QObject"), is_list: false, is_readonly: false, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("parentWindowChanged"), read: Some("parentWindow"), write: Some("setParentWindow"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "relativeX", ty: Some("int"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("relativeXChanged"), read: Some("relativeX"), write: Some("setRelativeX"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "relativeY", ty: Some("int"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("relativeYChanged"), read: Some("relativeY"), write: Some("setRelativeY"), reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "grabFocusChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "parentWindowChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "relativeXChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "relativeYChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "onClosed",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "onParentWindowChanged",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
            ApiMethodContract {
                name: "reposition",
                return_type: None,
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: false,
                params: &[
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell._Window",
        name: "QsWindow",
        internal_name: "WindowInterface",
        kind: "cpp",
        source: "_Window/quickshell-window.qmltypes",
        prototype: Some("Reloadable"),
        access_semantics: Some("reference"),
        creatable: false,
        singleton: false,
        attached_type: Some("QsWindowAttached"),
        parent_property: None,
        default_property: Some("data"),
        exports: &["Quickshell._Window/QsWindow 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "backingWindowVisible", ty: Some("bool"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("backingWindowVisibleChanged"), read: Some("isBackingWindowVisible"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "color", ty: Some("QColor"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("colorChanged"), read: Some("color"), write: Some("setColor"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "contentItem", ty: Some("QQuickItem"), is_list: false, is_readonly: true, is_pointer: true, is_constant: true, is_alias: false, is_default: false, notify: None, read: Some("contentItem"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "data", ty: Some("QObject"), is_list: true, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: true, notify: None, read: Some("data"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "devicePixelRatio", ty: Some("double"), is_list: false, is_readonly: true, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("devicePixelRatioChanged"), read: Some("devicePixelRatio"), write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "height", ty: Some("int"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("heightChanged"), read: Some("height"), write: Some("setHeight"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "implicitHeight", ty: Some("int"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("implicitHeightChanged"), read: Some("implicitHeight"), write: Some("setImplicitHeight"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "implicitWidth", ty: Some("int"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("implicitWidthChanged"), read: Some("implicitWidth"), write: Some("setImplicitWidth"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "mask", ty: Some("PendingRegion"), is_list: false, is_readonly: false, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("maskChanged"), read: Some("mask"), write: Some("setMask"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "screen", ty: Some("QuickshellScreenInfo"), is_list: false, is_readonly: false, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("screenChanged"), read: Some("screen"), write: Some("setScreen"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "surfaceFormat", ty: Some("QsSurfaceFormat"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("surfaceFormatChanged"), read: Some("surfaceFormat"), write: Some("setSurfaceFormat"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "updatesEnabled", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("updatesEnabledChanged"), read: Some("updatesEnabled"), write: Some("setUpdatesEnabled"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "visible", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("visibleChanged"), read: Some("isVisible"), write: Some("setVisible"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "width", ty: Some("int"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: Some("widthChanged"), read: Some("width"), write: Some("setWidth"), reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "windowTransform", ty: Some("QObject"), is_list: false, is_readonly: true, is_pointer: true, is_constant: false, is_alias: false, is_default: false, notify: Some("windowTransformChanged"), read: Some("windowTransform"), write: None, reset: None, bindable: None, default: None },
        ],
        signals: &[
            ApiSignalContract {
                name: "backingWindowVisibleChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "closed",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "colorChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "devicePixelRatioChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "heightChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "implicitHeightChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "implicitWidthChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "maskChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "resourcesLost",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "screenChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "surfaceFormatChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "updatesEnabledChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "visibleChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "widthChanged",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "windowConnected",
                params: &[
                ],
            },
            ApiSignalContract {
                name: "windowTransformChanged",
                params: &[
                ],
            },
        ],
        methods: &[
            ApiMethodContract {
                name: "itemPosition",
                return_type: Some("QPointF"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: true,
                params: &[
                    ApiParamContract { name: "item", ty: Some("QQuickItem"), is_list: false, is_pointer: true },
                ],
            },
            ApiMethodContract {
                name: "itemRect",
                return_type: Some("QRectF"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: true,
                params: &[
                    ApiParamContract { name: "item", ty: Some("QQuickItem"), is_list: false, is_pointer: true },
                ],
            },
            ApiMethodContract {
                name: "mapFromItem",
                return_type: Some("QPointF"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: true,
                params: &[
                    ApiParamContract { name: "item", ty: Some("QQuickItem"), is_list: false, is_pointer: true },
                    ApiParamContract { name: "point", ty: Some("QPointF"), is_list: false, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "mapFromItem",
                return_type: Some("QPointF"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: true,
                params: &[
                    ApiParamContract { name: "item", ty: Some("QQuickItem"), is_list: false, is_pointer: true },
                    ApiParamContract { name: "x", ty: Some("double"), is_list: false, is_pointer: false },
                    ApiParamContract { name: "y", ty: Some("double"), is_list: false, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "mapFromItem",
                return_type: Some("QRectF"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: true,
                params: &[
                    ApiParamContract { name: "item", ty: Some("QQuickItem"), is_list: false, is_pointer: true },
                    ApiParamContract { name: "rect", ty: Some("QRectF"), is_list: false, is_pointer: false },
                ],
            },
            ApiMethodContract {
                name: "mapFromItem",
                return_type: Some("QRectF"),
                return_is_list: false,
                return_is_pointer: false,
                is_constructor: false,
                is_constant: true,
                params: &[
                    ApiParamContract { name: "item", ty: Some("QQuickItem"), is_list: false, is_pointer: true },
                    ApiParamContract { name: "x", ty: Some("double"), is_list: false, is_pointer: false },
                    ApiParamContract { name: "y", ty: Some("double"), is_list: false, is_pointer: false },
                    ApiParamContract { name: "width", ty: Some("double"), is_list: false, is_pointer: false },
                    ApiParamContract { name: "height", ty: Some("double"), is_list: false, is_pointer: false },
                ],
            },
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell._Window",
        name: "panelAnchors",
        internal_name: "Anchors",
        kind: "cpp",
        source: "_Window/quickshell-window.qmltypes",
        prototype: None,
        access_semantics: Some("value"),
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell._Window/panelAnchors 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "bottom", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "left", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "right", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: None },
            ApiPropertyContract { name: "top", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: None, read: None, write: None, reset: None, bindable: None, default: None },
        ],
        signals: &[
        ],
        methods: &[
        ],
        enums: &[
        ],
    },
    ApiTypeContract {
        module: "Quickshell._Window",
        name: "surfaceFormat",
        internal_name: "QsSurfaceFormat",
        kind: "cpp",
        source: "_Window/quickshell-window.qmltypes",
        prototype: None,
        access_semantics: Some("value"),
        creatable: true,
        singleton: false,
        attached_type: None,
        parent_property: None,
        default_property: None,
        exports: &["Quickshell._Window/surfaceFormat 0.0"],
        export_revisions: &[0],
        interfaces: &[],
        properties: &[
            ApiPropertyContract { name: "opaque", ty: Some("bool"), is_list: false, is_readonly: false, is_pointer: false, is_constant: false, is_alias: false, is_default: false, notify: None, read: None, write: Some("setOpaque"), reset: None, bindable: None, default: None },
        ],
        signals: &[
        ],
        methods: &[
        ],
        enums: &[
        ],
    },
];
// END GENERATED API CONTRACT (generate_quickshell_api.py)

pub(crate) fn contract_kind(property: &ApiPropertyContract) -> PropertyKind {
    if property.is_list {
        return PropertyKind::List;
    }
    let ty = property.ty.unwrap_or("alias");
    if ty.starts_with("list<") {
        return PropertyKind::List;
    }
    match ty {
        "bool" => PropertyKind::Bool,
        "int" | "uint" | "qlonglong" | "qsizetype" => PropertyKind::Int,
        "double" | "float" | "real" => PropertyKind::Real,
        "string" | "QString" => PropertyKind::String,
        "color" | "QColor" => PropertyKind::Color,
        "url" | "QUrl" => PropertyKind::Url,
        "point" | "QPoint" | "QPointF" => PropertyKind::Point,
        "rect" | "QRect" | "QRectF" => PropertyKind::Rect,
        "size" | "QSize" | "QSizeF" => PropertyKind::Size,
        "date" | "QDateTime" => PropertyKind::Date,
        "font" | "QFont" => PropertyKind::Font,
        "QStringList" | "QVariantList" | "QObjectList" => PropertyKind::List,
        _ if ty.starts_with("QList<") => PropertyKind::List,
        _ if ty.ends_with("::Enum") || ty.ends_with("::Flags") || ty.starts_with("Qt::") => {
            PropertyKind::Int
        }
        _ => PropertyKind::Var,
    }
}

/// Explicit metadata limitations where runtime behaviour deliberately retains a
/// coarser/different representation from the qmltypes contract. Keep this list
/// tiny and tested rather than silently skipping mismatches.
fn runtime_kind_override(type_name: &str, property: &ApiPropertyContract) -> Option<PropertyKind> {
    match (type_name, property.name) {
        // freedesktop D-Bus / Quickshell exposes the raw degradation reason
        // string (e.g. "high-operating-temperature"); the enum contract type is
        // still recorded in API_TYPES and checked by conformance.
        ("PowerProfiles", "degradationReason") => Some(PropertyKind::String),
        _ => None,
    }
}

/// Runtime `PropertyKind` after applying the documented metadata limitations.
pub(crate) fn runtime_property_kind(
    type_name: &str,
    property: &ApiPropertyContract,
) -> PropertyKind {
    runtime_kind_override(type_name, property).unwrap_or_else(|| contract_kind(property))
}

fn property_default(name: &str, kind: PropertyKind) -> QmlValue {
    match kind {
        PropertyKind::Bool => QmlValue::Bool(matches!(
            name,
            "visible"
                | "enabled"
                | "respectInhibitors"
                | "resizeChild"
                | "grabFocus"
                | "aboveWindows"
                | "updatesEnabled"
                | "live"
                | "active"
                | "terminal"
        )),
        PropertyKind::Real | PropertyKind::Int => QmlValue::Number(
            if matches!(name, "scale" | "devicePixelRatio" | "opacity" | "volume" | "rate") {
                1.0
            } else {
                0.0
            },
        ),
        PropertyKind::String | PropertyKind::Url => QmlValue::String(String::new()),
        PropertyKind::Color => QmlValue::String("transparent".into()),
        PropertyKind::List => QmlValue::Array(Vec::new()),
        _ => QmlValue::Undefined,
    }
}

fn apply_property(meta: &mut TypeMetadata, type_name: &str, property: &ApiPropertyContract) {
    let kind = runtime_property_kind(type_name, property);
    // QML alias declarations without a `/*type*/` hint only expose the raw
    // alias syntax; keep an existing runtime kind when one is already known.
    let enforce_kind = property.ty != Some("alias") || runtime_kind_override(type_name, property).is_some();
    if let Some(existing) = meta.properties.iter_mut().find(|p| p.name == property.name) {
        if enforce_kind {
            existing.kind = kind;
        }
        existing.readonly = property.is_readonly;
        if existing.default == QmlValue::Undefined {
            let default = property_default(property.name, existing.kind);
            if !matches!(default, QmlValue::Undefined) {
                existing.default = default;
            }
        }
    } else {
        meta.properties.push(PropertyMeta {
            name: property.name.to_string(),
            kind,
            default: property_default(property.name, kind),
            readonly: property.is_readonly,
        });
    }
}

fn apply_signal(meta: &mut TypeMetadata, signal: &ApiSignalContract) {
    let params: Vec<String> = signal.params.iter().map(|p| p.name.to_string()).collect();
    if let Some(existing) = meta.signals.iter_mut().find(|s| s.name == signal.name) {
        existing.params = params;
    } else {
        meta.signals.push(SignalMeta {
            name: signal.name.to_string(),
            params,
        });
    }
}

fn apply_methods(meta: &mut TypeMetadata, methods: &[ApiMethodContract]) {
    let mut names: Vec<&str> = methods.iter().map(|m| m.name).collect();
    names.sort_unstable();
    names.dedup();
    for name in names {
        let overloads: Vec<&ApiMethodContract> =
            methods.iter().filter(|m| m.name == name).collect();
        let signatures: Vec<Vec<String>> = overloads
            .iter()
            .map(|m| m.params.iter().map(|p| p.name.to_string()).collect())
            .collect();
        let canonical = signatures.first().cloned().unwrap_or_default();
        let matches_overload = |params: &[String]| signatures.iter().any(|sig| sig == params);
        if let Some(existing) = meta.methods.iter_mut().find(|m| m.name == name) {
            if !matches_overload(&existing.params) {
                existing.params = canonical;
            }
        } else {
            meta.methods.push(MethodMeta {
                name: name.to_string(),
                params: canonical,
                description: String::new(),
            });
        }
    }
}

fn resolve_prototype<'a>(
    prototype: &str,
    all: &'a [ApiTypeContract],
    self_name: &str,
) -> Option<&'a ApiTypeContract> {
    all.iter().find(|candidate| {
        candidate.name != self_name
            && (candidate.internal_name == prototype || candidate.name == prototype)
    })
}

fn apply_contract_type(
    meta: &mut TypeMetadata,
    contract: &ApiTypeContract,
    all: &[ApiTypeContract],
    visited: &mut HashSet<&'static str>,
) {
    if !visited.insert(contract.name) {
        return;
    }
    // Apply base contract members first so derived declarations win on
    // overrides (QML aliases over C++ base properties, etc.).
    if let Some(prototype) = contract.prototype {
        if let Some(base) = resolve_prototype(prototype, all, contract.name) {
            apply_contract_type(meta, base, all, visited);
        }
    }
    if let Some(default_property) = contract.default_property {
        if meta.default_property.is_none() {
            meta.default_property = Some(default_property.to_string());
        }
    }
    for property in contract.properties {
        apply_property(meta, contract.name, property);
    }
    for signal in contract.signals {
        apply_signal(meta, signal);
    }
    apply_methods(meta, contract.methods);
}

pub(crate) fn install_parity_types(engine: &mut Engine) {
    for contract in API_TYPES {
        let mut meta = engine
            .types()
            .get(contract.name)
            .cloned()
            .unwrap_or_else(|| TypeMetadata::new(contract.name));
        let mut visited = HashSet::new();
        apply_contract_type(&mut meta, contract, API_TYPES, &mut visited);
        engine.register_type(meta);
    }
}

/// Reassert the fixture contract after all behavioural modules have refined
/// or extended the type registry. Extra runtime properties/signals/methods are
/// preserved; fixture members keep their declared readonly/list/kind metadata
/// and parameter names.
pub(crate) fn align_fixture_metadata(engine: &mut Engine) {
    for contract in API_TYPES {
        let mut meta = engine
            .types()
            .get(contract.name)
            .cloned()
            .unwrap_or_else(|| TypeMetadata::new(contract.name));
        let mut visited = HashSet::new();
        apply_contract_type(&mut meta, contract, API_TYPES, &mut visited);
        engine.register_type(meta);
    }
}
