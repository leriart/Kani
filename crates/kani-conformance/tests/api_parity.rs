//! Quickshell 0.3.2 API parity matrix pinned as a checked-in fixture.
//!
//! The fixture (schema_version 2) is generated from the Quickshell 0.3.2
//! `.qmltypes` metadata plus `qmldir`-exported QML types. It records real
//! property metadata (type/isList/isReadonly/pointer/notify/default),
//! signal/method parameter names and types, method return types, enum
//! declarations, prototypes/inheritance and exports/revisions.
//! `crates/kani-conformance/tools/generate_quickshell_api.py` regenerates it.
//!
//! These tests compare that self-contained matrix against the runtime's
//! generated metadata contract and live `kani-runtime` type registry without
//! touching Qt or a display.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use kani_conformance::corpus::{
    CorpusRoot, KABUTO_SKIPPED_DIRS, collect_qml_files, locate_kabuto_root,
};
use kani_runtime::Runtime;
use kani_runtime::types::{
    ApiTypeContract, expected_property_kind, quickshell_api_types, runtime_property_kind,
};
use qml_runtime::QmlValue;
use qml_syntax::{ObjectDecl, PropertyKind, ValueExpr, parse_file};
use serde_json::Value;

// QML alias declarations without a `/*type*/` hint cannot be mapped to a
// concrete PropertyKind from QML syntax alone. Presence and readonly metadata
// are still checked; the kind check is explicitly exempted for these entries.
// Keep this list exact so any new untyped alias is caught.
const ALIAS_WITHOUT_TYPE_HINT: &[&str] = &[
    "ClippingRectangle.contentItem",
    "ClippingWrapperRectangle.child",
    "ClippingWrapperRectangleInternal.__implicitHeightInternal",
    "ClippingWrapperRectangleInternal.__implicitWidthInternal",
    "IconImage.status",
    "WrapperRectangle.child",
];

// Explicit runtime metadata limitations with a deliberate representation
// different from the qmltypes contract. Each entry is still checked for
// presence/readonly/list metadata; only the kind uses the runtime override.
const KIND_LIMITATIONS: &[(&str, &str, PropertyKind)] = &[
    // PerformanceDegradationReason enum in qmltypes, but the runtime service
    // exposes the raw freedesktop D-Bus reason string.
    ("PowerProfiles", "degradationReason", PropertyKind::String),
];

// External qmltypes prototype names that are not themselves exported as a
// Quickshell 0.3.2 type (or are Qt/QtQuick bases). Resolved Quickshell
// prototypes are tested as real inheritance links below.
const EXTERNAL_PROTOTYPES: &[&str] = &[
    "Item",
    "MouseArea",
    "PostReloadHook",
    "ProxyWindowBase",
    "QAbstractListModel",
    "QObject",
    "QQuickItem",
    "Rectangle",
    "qs::service::pipewire::PwObjectIface",
];

// Runtime-only Quickshell/helper types registered for Kabuto compatibility
// that are not exported by the Quickshell 0.3.2 matrix. These are explicit,
// checked extras (not silently ignored): services helpers/models, legacy
// aliases and grouped-property helpers used by Quickshell surfaces.
const QUICKSHELL_EXTRA_TYPES: &[&str] = &[
    "BluetoothGeneric", "BluetoothScan", "Clipboard", "ClipboardEntry", "ClipboardHistory",
    "DBusMenu", "DesktopEntriesService", "IconLabel", "Ids", "NMSettings", "NetworkAction",
    "NetworkConnection", "NetworkKey", "NetworkManager", "Networks", "NotificationBase",
    "NotificationChanged", "NotificationServerCore", "NotificationUpdates", "Pam",
    "PamContextBase", "PanelAnchors", "PanelMargins", "PanelWindowBackground", "Polkit",
    "PolkitAgentBase", "ProxyWindowBase", "PwCore", "PwObject", "QsMenuAction", "QsWindowAttached",
    "RawLevelSource", "RawLevelsParser", "ScreenCorner", "ScreencopyFrame", "ShellModel",
    "SystemTrayCore", "UPowerCore", "UntypedObjectModel", "Wayland", "X11Connection", "X11Window",
    "anchor", "anchor.margins", "anchor.rect", "anchorRect", "constraintSize", "maximumSize",
    "minimumSize", "offset", "sourceSize",
];

// QtQuick/Qt/QtControls/QtDialogs/QtMultimedia/Kirigami and grouped-value
// adapters registered by the runtime outside the Quickshell API matrix.
const QT_ADAPTER_TYPES: &[&str] = &[
    "AbstractApplicationWindow", "AbstractButton", "AbstractCard", "AbstractListItem",
    "Accessible", "Action", "ActionToolBar", "Anchors", "AnimatedImage", "AppletInterface",
    "ApplicationHeader", "ApplicationWindow", "AudioInput", "AudioOutput", "BasicListItem",
    "Behavior", "Binding", "Blend", "BrightnessContrast", "BusyIndicator", "Button", "Canvas",
    "CanvasContext2D", "CanvasGradient", "CanvasPattern", "Card", "CheckBox", "CheckDelegate",
    "ColorAnimation", "ColorDialog", "ColorOverlay", "Colorize", "Column", "ColumnLayout",
    "ComboBox", "Component", "Config", "ConfigModel", "ConfigPropertyMap", "ConicalGradient",
    "Connections", "Container", "ContainmentItem", "Control", "DataSource", "DelayButton",
    "Desaturate", "Dialog", "DialogButton", "DialogButtonBox", "DirectionalBlur",
    "DisplacementMap", "DragHandler", "Drawer", "DropShadow", "FastBlur", "FileDialog",
    "Flickable", "Flow", "FocusScope", "FolderDialog", "FontDialog", "FontLoader", "FontMetrics",
    "Footer", "FormLayout", "Frame", "FrameAnimation", "FrameSvgItem", "GammaAdjust",
    "GaussianBlur", "GlobalDrawer", "Glow", "Gradient", "GradientStop", "Grid", "GridLayout",
    "GridView", "GroupBox", "Header", "HeaderView", "Heading", "HoverHandler", "HueSaturation",
    "Icon", "IconItem", "Image", "InlineMessage", "InnerShadow", "Instantiator", "IntValidator",
    "Item", "ItemDelegate", "ItemGrabResult", "ItemSeparator", "KeyEvent", "Keys", "Label",
    "Layout", "Levels", "LinearGradient", "ListElement", "ListModel", "ListView", "Loader",
    "Magnifier", "MaskedBlur", "Matrix4x4", "MediaMetaData", "MediaPlayer", "Menu", "MenuItem",
    "MenuSeparator", "MessageDialog", "MouseArea", "MultiEffect", "NavigationTabBar",
    "NumberAnimation", "OpacityAnimator", "OpacityMask", "OverlayDrawer", "OverlaySheet", "Page",
    "PageIndicator", "Pane", "ParallelAnimation", "PasswordField", "PathAngleArc", "PathArc",
    "PathCubic", "PathLine", "PathMove", "PathPolyline", "PathQuad", "PathSvg", "PauseAnimation",
    "Perspective", "PlaceholderMessage", "Plasmoid", "PlasmoidItem", "PointHandler", "Popup",
    "ProgressBar", "PromptDialog", "PropertyAnimation", "PropertyChanges", "Qt", "QtObject",
    "RadialBlur", "RadialGradient", "RadioButton", "RadioDelegate", "RangeSlider", "Rectangle",
    "RectangularGlow", "Repeater", "RotationAnimation", "RotationAnimator", "RoundButton", "Row",
    "RowLayout", "Saturation", "Scale", "ScaleAnimator", "ScriptAction", "ScrollBar", "ScrollView",
    "ScrollablePage", "Separator", "SequentialAnimation", "Settings", "ShaderEffect",
    "ShaderEffectSource", "Shape", "ShapePath", "Shortcut", "Slider", "SoundEffect", "SpinBox",
    "SplitView", "StackView", "State", "Subtitle", "Svg", "SvgItem", "SwipeDelegate",
    "SwipeListItem", "SwipeView", "Switch", "SwitchDelegate", "TabBar", "TabButton", "TapHandler",
    "Text", "TextArea", "TextField", "TextInput", "TextMetrics", "Threshold", "Timer", "Title",
    "Toast", "ToolBar", "ToolButton", "ToolTip", "Transition", "Translate", "Tumbler", "Video",
    "VideoFrameRelay", "VideoOutput", "WallpaperItem", "WheelHandler", "Window", "WindowThumbnail",
    "ZoomBlur", "border", "drag", "font", "layer", "point", "rect", "section", "size",
];

fn fixture() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/quickshell-0.3.2-api.json");
    let text = std::fs::read_to_string(&path).expect("API matrix fixture readable");
    serde_json::from_str(&text).expect("API matrix fixture is valid JSON")
}

fn json_str<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

fn json_bool(value: &Value, key: &str) -> bool {
    value
        .get(key)
        .and_then(Value::as_bool)
        .unwrap_or_else(|| panic!("missing boolean field {key} in {value}"))
}

fn json_string_list(value: &Value) -> Vec<&str> {
    value
        .as_array()
        .expect("array fixture field")
        .iter()
        .map(|entry| entry.as_str().expect("string fixture entry"))
        .collect()
}

fn contract_by_name() -> BTreeMap<&'static str, &'static ApiTypeContract> {
    quickshell_api_types()
        .iter()
        .map(|contract| (contract.name, contract))
        .collect()
}

fn resolve_prototype<'a>(
    current: &ApiTypeContract,
    prototype: &str,
    all: &'a [ApiTypeContract],
) -> Option<&'a ApiTypeContract> {
    all.iter().find(|candidate| {
        candidate.name != current.name
            && (candidate.internal_name == prototype || candidate.name == prototype)
    })
}

fn effective_chain(mut current: &'static ApiTypeContract) -> Vec<&'static ApiTypeContract> {
    let mut chain = Vec::new();
    let mut seen = BTreeSet::new();
    while seen.insert(current.name) {
        chain.push(current);
        let Some(prototype) = current.prototype else {
            break;
        };
        let Some(base) = resolve_prototype(current, prototype, quickshell_api_types()) else {
            break;
        };
        current = base;
    }
    chain.reverse();
    chain
}

fn effective_properties(
    contract: &'static ApiTypeContract,
) -> BTreeMap<&'static str, &'static kani_runtime::types::ApiPropertyContract> {
    let mut map = BTreeMap::new();
    for entry in effective_chain(contract) {
        for property in entry.properties {
            map.insert(property.name, property);
        }
    }
    map
}

fn effective_signals(
    contract: &'static ApiTypeContract,
) -> BTreeMap<&'static str, &'static kani_runtime::types::ApiSignalContract> {
    let mut map = BTreeMap::new();
    for entry in effective_chain(contract) {
        for signal in entry.signals {
            map.insert(signal.name, signal);
        }
    }
    map
}

fn effective_methods(
    contract: &'static ApiTypeContract,
) -> BTreeMap<&'static str, Vec<&'static kani_runtime::types::ApiMethodContract>> {
    let mut map: BTreeMap<&'static str, Vec<_>> = BTreeMap::new();
    for entry in effective_chain(contract) {
        let mut names = BTreeSet::new();
        for method in entry.methods {
            names.insert(method.name);
        }
        for name in names {
            let overloads = entry
                .methods
                .iter()
                .filter(|method| method.name == name)
                .collect();
            map.insert(name, overloads);
        }
    }
    map
}

fn param_names(params: &[kani_runtime::types::ApiParamContract]) -> Vec<String> {
    params.iter().map(|param| param.name.to_string()).collect()
}

#[test]
fn quickshell_api_fixture_is_complete_and_stable() {
    let api = fixture();
    assert_eq!(api["schema_version"], 2);
    assert_eq!(api["quickshell_version"], "0.3.2");
    assert_eq!(api["module_count"], 30);
    assert_eq!(api["type_count"], 157);
    assert_eq!(api["counts"]["modules"], 30);
    assert_eq!(api["counts"]["types"], 157);
    assert_eq!(api["counts"]["cpp_types"], 149);
    assert_eq!(api["counts"]["qml_types"], 8);
    assert_eq!(api["counts"]["properties"], 672);
    assert_eq!(api["counts"]["signals"], 554);
    assert_eq!(api["counts"]["methods"], 304);
    assert_eq!(api["counts"]["enums"], 35);
    let doc = api["schema_doc"].as_object().expect("schema_doc documented");
    for key in [
        "module_map",
        "module_imports",
        "type_fields",
        "property_fields",
        "param_fields",
        "method_fields",
        "enum_fields",
    ] {
        assert!(doc.contains_key(key), "schema_doc missing {key}");
    }
    assert!(api["module_imports"].as_object().unwrap()["Quickshell.Wayland"]
        .as_array()
        .unwrap()
        .iter()
        .any(|entry| entry == "Quickshell.Wayland._WlrLayerShell"));

    let mut modules = 0usize;
    let mut types = 0usize;
    let mut qml_types = BTreeSet::new();
    let mut properties = 0usize;
    let mut signals = 0usize;
    let mut methods = 0usize;
    let mut enums = 0usize;
    for (module, entries) in api["modules"].as_object().unwrap() {
        modules += 1;
        for (name, info) in entries.as_object().unwrap() {
            types += 1;
            assert_eq!(info["kind"].as_str().unwrap() == "qml", info["kind"] == "qml");
            assert!(info["source"].as_str().is_some(), "{module}/{name} source");
            assert!(!info["exports"].as_array().unwrap().is_empty());
            for export in info["exports"].as_array().unwrap() {
                assert!(
                    export.as_str().unwrap().starts_with(&format!("{module}/{name} ")),
                    "bad export {export} for {module}/{name}"
                );
            }
            assert!(info["export_revisions"].is_array());
            assert!(info["interfaces"].is_array());
            if info["kind"] == "qml" {
                qml_types.insert(name.clone());
            } else {
                assert!(
                    !info["export_revisions"].as_array().unwrap().is_empty(),
                    "{module}/{name} missing export revisions"
                );
            }
            for prop in info["properties"].as_array().unwrap() {
                properties += 1;
                for key in [
                    "name",
                    "type",
                    "is_list",
                    "is_readonly",
                    "is_pointer",
                    "is_constant",
                    "is_alias",
                    "is_default",
                    "notify",
                    "read",
                    "write",
                    "reset",
                    "bindable",
                    "default",
                ] {
                    assert!(prop.get(key).is_some(), "{module}/{name} property missing {key}");
                }
            }
            for signal in info["signals"].as_array().unwrap() {
                signals += 1;
                for param in signal["params"].as_array().unwrap() {
                    for key in ["name", "type", "is_list", "is_pointer"] {
                        assert!(param.get(key).is_some(), "signal param missing {key}");
                    }
                }
            }
            for method in info["methods"].as_array().unwrap() {
                methods += 1;
                for key in [
                    "name",
                    "return_type",
                    "return_is_list",
                    "return_is_pointer",
                    "is_constructor",
                    "is_constant",
                    "params",
                ] {
                    assert!(method.get(key).is_some(), "method missing {key}");
                }
            }
            for enum_decl in info["enums"].as_array().unwrap() {
                enums += 1;
                for key in ["name", "type", "values"] {
                    assert!(enum_decl.get(key).is_some(), "enum missing {key}");
                }
            }
        }
    }
    assert_eq!(modules, 30);
    assert_eq!(types, 157);
    assert_eq!(properties, 672);
    assert_eq!(signals, 554);
    assert_eq!(methods, 304);
    assert_eq!(enums, 35);
    assert_eq!(
        qml_types,
        BTreeSet::from([
            "ClippingRectangle".to_string(),
            "ClippingWrapperRectangle".to_string(),
            "ClippingWrapperRectangleInternal".to_string(),
            "FileView".to_string(),
            "IconImage".to_string(),
            "WrapperItem".to_string(),
            "WrapperMouseArea".to_string(),
            "WrapperRectangle".to_string(),
        ])
    );
    assert!(properties + signals + methods > 1500);
}

#[test]
fn runtime_contract_matches_enriched_fixture() {
    let api = fixture();
    let contracts = quickshell_api_types();
    let by_name = contract_by_name();
    assert_eq!(contracts.len(), api["type_count"].as_u64().unwrap() as usize);
    let mut checked = 0usize;
    let mut prop_count = 0usize;
    let mut signal_count = 0usize;
    let mut method_count = 0usize;
    let mut enum_count = 0usize;
    for (module, entries) in api["modules"].as_object().unwrap() {
        for (name, info) in entries.as_object().unwrap() {
            let contract = by_name
                .get(name.as_str())
                .unwrap_or_else(|| panic!("runtime contract missing {module}/{name}"));
            assert_eq!(contract.module, module, "{name} module");
            assert_eq!(contract.internal_name, info["internal_name"].as_str().unwrap());
            assert_eq!(contract.kind, info["kind"].as_str().unwrap());
            assert_eq!(contract.source, info["source"].as_str().unwrap());
            assert_eq!(contract.prototype, json_str(info, "prototype"));
            assert_eq!(contract.access_semantics, json_str(info, "access_semantics"));
            assert_eq!(contract.creatable, json_bool(info, "creatable"));
            assert_eq!(contract.singleton, json_bool(info, "singleton"));
            assert_eq!(contract.attached_type, json_str(info, "attached_type"));
            assert_eq!(contract.parent_property, json_str(info, "parent_property"));
            assert_eq!(contract.default_property, json_str(info, "default_property"));
            assert_eq!(
                contract.exports,
                json_string_list(&info["exports"]).as_slice(),
                "{name} exports"
            );
            assert_eq!(
                contract.export_revisions,
                info["export_revisions"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|value| value.as_i64().unwrap())
                    .collect::<Vec<_>>()
                    .as_slice(),
                "{name} revisions"
            );
            assert_eq!(
                contract.interfaces,
                json_string_list(&info["interfaces"]).as_slice(),
                "{name} interfaces"
            );
            let fixture_props = info["properties"].as_array().unwrap();
            assert_eq!(contract.properties.len(), fixture_props.len(), "{name} properties");
            for (prop, fixture_prop) in contract.properties.iter().zip(fixture_props) {
                prop_count += 1;
                assert_eq!(prop.name, fixture_prop["name"].as_str().unwrap());
                assert_eq!(prop.ty, json_str(fixture_prop, "type"), "{name}.{} type", prop.name);
                assert_eq!(prop.is_list, json_bool(fixture_prop, "is_list"));
                assert_eq!(prop.is_readonly, json_bool(fixture_prop, "is_readonly"));
                assert_eq!(prop.is_pointer, json_bool(fixture_prop, "is_pointer"));
                assert_eq!(prop.is_constant, json_bool(fixture_prop, "is_constant"));
                assert_eq!(prop.is_alias, json_bool(fixture_prop, "is_alias"));
                assert_eq!(prop.is_default, json_bool(fixture_prop, "is_default"));
                assert_eq!(prop.notify, json_str(fixture_prop, "notify"));
                assert_eq!(prop.read, json_str(fixture_prop, "read"));
                assert_eq!(prop.write, json_str(fixture_prop, "write"));
                assert_eq!(prop.reset, json_str(fixture_prop, "reset"));
                assert_eq!(prop.bindable, json_str(fixture_prop, "bindable"));
                assert_eq!(prop.default, json_str(fixture_prop, "default"));
            }
            let fixture_signals = info["signals"].as_array().unwrap();
            assert_eq!(contract.signals.len(), fixture_signals.len(), "{name} signals");
            for (signal, fixture_signal) in contract.signals.iter().zip(fixture_signals) {
                signal_count += 1;
                assert_eq!(signal.name, fixture_signal["name"].as_str().unwrap());
                let fixture_params = fixture_signal["params"].as_array().unwrap();
                assert_eq!(signal.params.len(), fixture_params.len(), "{name}.{} params", signal.name);
                for (param, fixture_param) in signal.params.iter().zip(fixture_params) {
                    assert_eq!(param.name, fixture_param["name"].as_str().unwrap());
                    assert_eq!(param.ty, json_str(fixture_param, "type"));
                    assert_eq!(param.is_list, json_bool(fixture_param, "is_list"));
                    assert_eq!(param.is_pointer, json_bool(fixture_param, "is_pointer"));
                }
            }
            let fixture_methods = info["methods"].as_array().unwrap();
            assert_eq!(contract.methods.len(), fixture_methods.len(), "{name} methods");
            for (method, fixture_method) in contract.methods.iter().zip(fixture_methods) {
                method_count += 1;
                assert_eq!(method.name, fixture_method["name"].as_str().unwrap());
                assert_eq!(method.return_type, json_str(fixture_method, "return_type"));
                assert_eq!(method.return_is_list, json_bool(fixture_method, "return_is_list"));
                assert_eq!(
                    method.return_is_pointer,
                    json_bool(fixture_method, "return_is_pointer")
                );
                assert_eq!(method.is_constructor, json_bool(fixture_method, "is_constructor"));
                assert_eq!(method.is_constant, json_bool(fixture_method, "is_constant"));
                let fixture_params = fixture_method["params"].as_array().unwrap();
                assert_eq!(method.params.len(), fixture_params.len(), "{name}.{} params", method.name);
                for (param, fixture_param) in method.params.iter().zip(fixture_params) {
                    assert_eq!(param.name, fixture_param["name"].as_str().unwrap());
                    assert_eq!(param.ty, json_str(fixture_param, "type"));
                    assert_eq!(param.is_list, json_bool(fixture_param, "is_list"));
                    assert_eq!(param.is_pointer, json_bool(fixture_param, "is_pointer"));
                }
            }
            let fixture_enums = info["enums"].as_array().unwrap();
            assert_eq!(contract.enums.len(), fixture_enums.len(), "{name} enums");
            for (enum_decl, fixture_enum) in contract.enums.iter().zip(fixture_enums) {
                enum_count += 1;
                assert_eq!(enum_decl.name, fixture_enum["name"].as_str().unwrap());
                assert_eq!(enum_decl.ty, json_str(fixture_enum, "type"));
                assert_eq!(
                    enum_decl.values,
                    json_string_list(&fixture_enum["values"]).as_slice()
                );
            }
            checked += 1;
        }
    }
    assert_eq!(checked, 157);
    assert_eq!(prop_count, 672);
    assert_eq!(signal_count, 554);
    assert_eq!(method_count, 304);
    assert_eq!(enum_count, 35);
}

#[test]
fn api_parity_coverage_does_not_regress() {
    let api = fixture();
    let runtime = Runtime::new();
    let types = runtime.engine().types();
    let mut total_types = 0usize;
    let mut present_types = 0usize;
    let mut total_members = 0usize;
    let mut present_members = 0usize;
    for module in api["modules"].as_object().expect("modules").values() {
        for (type_name, info) in module.as_object().expect("module types") {
            total_types += 1;
            let Some(meta) = types.get(type_name) else {
                for kind in ["properties", "signals", "methods"] {
                    total_members += info[kind].as_array().map_or(0, Vec::len);
                }
                continue;
            };
            present_types += 1;
            let properties: BTreeSet<&str> = meta
                .properties
                .iter()
                .map(|property| property.name.as_str())
                .collect();
            let signals: BTreeSet<&str> = meta
                .signals
                .iter()
                .map(|signal| signal.name.as_str())
                .collect();
            let methods: BTreeSet<&str> = meta
                .methods
                .iter()
                .map(|method| method.name.as_str())
                .collect();
            for raw in info["properties"].as_array().expect("properties") {
                total_members += 1;
                if properties.contains(raw["name"].as_str().expect("property name")) {
                    present_members += 1;
                }
            }
            for raw in info["signals"].as_array().expect("signals") {
                total_members += 1;
                if signals.contains(raw["name"].as_str().expect("signal name")) {
                    present_members += 1;
                }
            }
            for raw in info["methods"].as_array().expect("methods") {
                total_members += 1;
                if methods.contains(raw["name"].as_str().expect("method name")) {
                    present_members += 1;
                }
            }
        }
    }
    eprintln!(
        "Quickshell 0.3.2 API coverage: types {present_types}/{total_types}, members {present_members}/{total_members}"
    );
    assert_eq!(total_types, 157);
    assert_eq!(total_members, 1530);
    assert_eq!(
        present_types, total_types,
        "type coverage regressed: {present_types}/{total_types}"
    );
    assert_eq!(
        present_members, total_members,
        "member coverage regressed: {present_members}/{total_members}"
    );
}

#[test]
fn every_quickshell_type_is_registered() {
    let api = fixture();
    let runtime = Runtime::new();
    let types = runtime.engine().types();
    let missing: Vec<String> = api["modules"]
        .as_object()
        .unwrap()
        .iter()
        .flat_map(|(module, entries)| {
            entries
                .as_object()
                .unwrap()
                .keys()
                .filter(|name| !types.contains(name))
                .map(move |name| format!("{module}/{name}"))
        })
        .collect();
    assert!(missing.is_empty(), "missing Quickshell types: {missing:?}");
}

#[test]
fn quickshell_member_metadata_matches_fixture() {
    let runtime = Runtime::new();
    let engine = runtime.engine();
    let types = engine.types();
    let mut failures = Vec::new();
    let mut property_checks = 0usize;
    let mut signal_checks = 0usize;
    let mut method_checks = 0usize;
    let mut overloaded_method_names = 0usize;
    let mut alias_kind_exemptions = 0usize;
    let mut pointer_types_mapped_to_var = 0usize;
    let mut kind_limitations_seen: BTreeSet<(&str, &str, String, String)> = BTreeSet::new();
    let mut declared_alias_props = BTreeSet::new();

    for contract in quickshell_api_types() {
        let Some(meta) = types.get(contract.name) else {
            failures.push(format!("missing type {}/{}", contract.module, contract.name));
            continue;
        };
        for property in contract.properties {
            if property.ty == Some("alias") {
                declared_alias_props.insert(format!("{}.{}", contract.name, property.name));
            }
        }
        let properties = effective_properties(contract);
        for property in properties.values() {
            property_checks += 1;
            let Some(meta_property) = meta.properties.iter().find(|p| p.name == property.name) else {
                failures.push(format!(
                    "missing property {}/{}.{}",
                    contract.module, contract.name, property.name
                ));
                continue;
            };
            if meta_property.readonly != property.is_readonly {
                failures.push(format!(
                    "readonly mismatch {}/{}.{}: runtime {} fixture {}",
                    contract.module,
                    contract.name,
                    property.name,
                    meta_property.readonly,
                    property.is_readonly
                ));
            }
            if property.is_list && meta_property.kind != PropertyKind::List {
                failures.push(format!(
                    "isList mismatch {}/{}.{}: runtime kind {:?} expected List",
                    contract.module, contract.name, property.name, meta_property.kind
                ));
            }
            if property.is_pointer {
                pointer_types_mapped_to_var += 1;
                if expected_property_kind(property) != PropertyKind::Var {
                    failures.push(format!(
                        "pointer mapping {}/{}.{}: expected Var, got {:?}",
                        contract.module,
                        contract.name,
                        property.name,
                        expected_property_kind(property)
                    ));
                }
            }
            if property.ty == Some("alias") {
                alias_kind_exemptions += 1;
                continue;
            }
            let contract_kind = expected_property_kind(property);
            let expected = runtime_property_kind(contract.name, property);
            if expected != contract_kind {
                kind_limitations_seen.insert((
                    contract.name,
                    property.name,
                    format!("{contract_kind:?}"),
                    format!("{expected:?}"),
                ));
            }
            if meta_property.kind != expected {
                failures.push(format!(
                    "property kind mismatch {}/{}.{}: runtime {:?} expected {:?} (type {:?}, list {}, pointer {})",
                    contract.module,
                    contract.name,
                    property.name,
                    meta_property.kind,
                    expected,
                    property.ty,
                    property.is_list,
                    property.is_pointer
                ));
            }
        }
        for signal in effective_signals(contract).values() {
            signal_checks += 1;
            let expected = param_names(signal.params);
            let Some(meta_signal) = meta.signals.iter().find(|s| s.name == signal.name) else {
                failures.push(format!(
                    "missing signal {}/{}.{}",
                    contract.module, contract.name, signal.name
                ));
                continue;
            };
            if meta_signal.params != expected {
                failures.push(format!(
                    "signal params mismatch {}/{}.{}: runtime {:?} fixture {:?}",
                    contract.module, contract.name, signal.name, meta_signal.params, expected
                ));
            }
        }
        for (method_name, overloads) in effective_methods(contract) {
            method_checks += 1;
            if overloads.len() > 1 {
                overloaded_method_names += 1;
            }
            let signatures: Vec<Vec<String>> =
                overloads.iter().map(|method| param_names(method.params)).collect();
            let Some(meta_method) = meta.methods.iter().find(|m| m.name == method_name) else {
                failures.push(format!(
                    "missing method {}/{}.{}",
                    contract.module, contract.name, method_name
                ));
                continue;
            };
            if !signatures.iter().any(|signature| *signature == meta_method.params) {
                failures.push(format!(
                    "method params mismatch {}/{}.{}: runtime {:?} fixture overloads {:?}",
                    contract.module, contract.name, method_name, meta_method.params, signatures
                ));
            }
        }
    }

    let allowlist: BTreeSet<String> = ALIAS_WITHOUT_TYPE_HINT
        .iter()
        .map(|entry| entry.to_string())
        .collect();
    assert_eq!(
        declared_alias_props, allowlist,
        "untyped QML alias metadata allowlist is out of date"
    );
    assert_eq!(alias_kind_exemptions, 10, "unexpected untyped alias inheritance count");
    let expected_limitations: BTreeSet<(&str, &str, String, String)> = KIND_LIMITATIONS
        .iter()
        .map(|(type_name, property_name, runtime_kind)| {
            let property = quickshell_api_types()
                .iter()
                .find(|contract| contract.name == *type_name)
                .and_then(|contract| {
                    contract
                        .properties
                        .iter()
                        .find(|property| property.name == *property_name)
                })
                .expect("kind limitation references a fixture property");
            (
                *type_name,
                *property_name,
                format!("{:?}", expected_property_kind(property)),
                format!("{runtime_kind:?}"),
            )
        })
        .collect();
    assert_eq!(
        kind_limitations_seen, expected_limitations,
        "kind limitation allowlist is out of date"
    );
    eprintln!(
        "Quickshell metadata checks: {property_checks} effective properties ({} pointer->Var, {alias_kind_exemptions} untyped-alias kind exemptions, {} explicit kind limitations), {signal_checks} signals, {method_checks} method names ({overloaded_method_names} overloaded)",
        pointer_types_mapped_to_var,
        kind_limitations_seen.len()
    );
    assert_eq!(kind_limitations_seen.len(), KIND_LIMITATIONS.len());
    assert!(pointer_types_mapped_to_var > 0);
    assert!(failures.is_empty(), "runtime metadata mismatches:\n{}", failures.join("\n"));
}

#[test]
fn quickshell_enum_maps_match_fixture() {
    let runtime = Runtime::new();
    let engine = runtime.engine();
    let mut failures = Vec::new();
    let mut enum_namespaces = 0usize;
    let mut enum_values = 0usize;
    let mut strict_namespace_names = 0usize;
    for contract in quickshell_api_types() {
        if contract.enums.is_empty() {
            continue;
        }
        let Some(global) = engine.global_value(contract.name) else {
            failures.push(format!(
                "missing enum namespace {}/{}",
                contract.module, contract.name
            ));
            continue;
        };
        let mut members: BTreeMap<String, QmlValue> = BTreeMap::new();
        match global {
            QmlValue::Map(map) => {
                for (key, value) in map {
                    members.insert(key, value);
                }
            }
            QmlValue::Object(id) => {
                if let Some(object) = engine.object(id) {
                    for property in &object.properties {
                        let value = engine
                            .get_property(id, &property.name)
                            .unwrap_or(QmlValue::Undefined);
                        members.insert(property.name.clone(), value);
                    }
                }
            }
            other => {
                failures.push(format!(
                    "enum namespace {} has non-map value {other:?}",
                    contract.name
                ));
                continue;
            }
        }
        let declared_non_enum: BTreeSet<&str> = contract
            .properties
            .iter()
            .map(|p| p.name)
            .chain(contract.signals.iter().map(|s| s.name))
            .chain(contract.methods.iter().map(|m| m.name))
            .collect();
        let strict_names = contract.properties.is_empty()
            && contract.signals.is_empty()
            && contract.methods.iter().all(|m| m.name == "toString");
        if strict_names {
            strict_namespace_names += 1;
        }
        for enum_decl in contract.enums {
            enum_namespaces += 1;
            let expected: BTreeSet<String> = enum_decl
                .values
                .iter()
                .map(|value| (*value).to_string())
                .collect();
            for value_name in &expected {
                enum_values += 1;
                match members.get(value_name) {
                    Some(QmlValue::Number(_)) => {}
                    Some(other) => failures.push(format!(
                        "enum {}/{} member {value_name} is not numeric: {other:?}",
                        contract.module, contract.name
                    )),
                    None => failures.push(format!(
                        "enum {}/{} missing member {value_name}",
                        contract.module, contract.name
                    )),
                }
            }
            if strict_names {
                let actual: BTreeSet<String> = members
                    .keys()
                    .filter(|key| !declared_non_enum.contains(key.as_str()))
                    .cloned()
                    .collect();
                if actual != expected {
                    let missing: Vec<_> = expected.difference(&actual).collect();
                    let extra: Vec<_> = actual.difference(&expected).collect();
                    failures.push(format!(
                        "enum {}/{} member set mismatch: missing {missing:?}, extra {extra:?}",
                        contract.module, contract.name
                    ));
                }
            }
        }
    }
    eprintln!(
        "Quickshell enum checks: {enum_namespaces} enum namespaces, {enum_values} values, {strict_namespace_names} exact member sets"
    );
    assert_eq!(enum_namespaces, 35);
    assert_eq!(strict_namespace_names, 34);
    assert!(failures.is_empty(), "enum metadata mismatches:\n{}", failures.join("\n"));
}

#[test]
fn prototypes_and_inheritance_mapping_is_consistent() {
    let runtime = Runtime::new();
    let types = runtime.engine().types();
    let contracts = quickshell_api_types();
    let mut failures = Vec::new();
    let mut resolved_links = 0usize;
    for contract in contracts {
        let Some(prototype) = contract.prototype else {
            continue;
        };
        let Some(meta) = types.get(contract.name) else {
            failures.push(format!("missing derived type {}", contract.name));
            continue;
        };
        if let Some(base) = resolve_prototype(contract, prototype, contracts) {
            resolved_links += 1;
            if !types.contains(base.name) {
                failures.push(format!("missing base type {} for {}", base.name, contract.name));
            }
            for base_property in base.properties {
                let Some(derived_property) = meta.properties.iter().find(|p| p.name == base_property.name) else {
                    failures.push(format!(
                        "inheritance gap {}: missing base {} property {}",
                        contract.name, base.name, base_property.name
                    ));
                    continue;
                };
                if contract
                    .properties
                    .iter()
                    .all(|own| own.name != base_property.name)
                {
                    if derived_property.readonly != base_property.is_readonly {
                        failures.push(format!(
                            "inherited readonly mismatch {}.{} from {}",
                            contract.name, base_property.name, base.name
                        ));
                    }
                    if base_property.ty != Some("alias") {
                        let expected = expected_property_kind(base_property);
                        if derived_property.kind != expected {
                            failures.push(format!(
                                "inherited kind mismatch {}.{} from {}: runtime {:?} expected {:?}",
                                contract.name,
                                base_property.name,
                                base.name,
                                derived_property.kind,
                                expected
                            ));
                        }
                    }
                }
            }
            for base_signal in base.signals {
                if !meta.signals.iter().any(|signal| signal.name == base_signal.name) {
                    failures.push(format!(
                        "inheritance gap {}: missing base {} signal {}",
                        contract.name, base.name, base_signal.name
                    ));
                }
            }
            for base_method in base.methods {
                if !meta.methods.iter().any(|method| method.name == base_method.name) {
                    failures.push(format!(
                        "inheritance gap {}: missing base {} method {}",
                        contract.name, base.name, base_method.name
                    ));
                }
            }
        } else if !EXTERNAL_PROTOTYPES.contains(&prototype) {
            failures.push(format!(
                "unresolved prototype mapping {} -> {prototype}",
                contract.name
            ));
        }
    }
    eprintln!("Quickshell prototype links checked: {resolved_links}");
    assert_eq!(resolved_links, 26);
    assert!(failures.is_empty(), "prototype/inheritance mismatches:\n{}", failures.join("\n"));
}

#[test]
fn qml_qmldir_exports_are_registered() {
    let runtime = Runtime::new();
    let types = runtime.engine().types();
    let contracts = contract_by_name();
    let expected = [
        ("Quickshell.Io", "FileView", "FileViewInternal"),
        ("Quickshell.Widgets", "ClippingRectangle", "Item"),
        (
            "Quickshell.Widgets",
            "ClippingWrapperRectangle",
            "ClippingWrapperRectangleInternal",
        ),
        (
            "Quickshell.Widgets",
            "ClippingWrapperRectangleInternal",
            "ClippingRectangle",
        ),
        ("Quickshell.Widgets", "IconImage", "Item"),
        ("Quickshell.Widgets", "WrapperItem", "Item"),
        ("Quickshell.Widgets", "WrapperMouseArea", "MouseArea"),
        ("Quickshell.Widgets", "WrapperRectangle", "Rectangle"),
    ];
    let mut qml_types = BTreeSet::new();
    for contract in quickshell_api_types() {
        if contract.kind == "qml" {
            qml_types.insert(contract.name);
        }
    }
    assert_eq!(
        qml_types,
        expected.iter().map(|(_, name, _)| *name).collect()
    );
    for (module, type_name, prototype) in expected {
        let contract = contracts
            .get(type_name)
            .unwrap_or_else(|| panic!("missing QML export contract {type_name}"));
        assert_eq!(contract.module, module);
        assert_eq!(contract.kind, "qml");
        assert_eq!(contract.prototype, Some(prototype));
        assert_eq!(contract.exports.len(), 1);
        assert_eq!(contract.exports[0], format!("{module}/{type_name} 0.0"));
        assert!(types.contains(type_name), "QML export {module}/{type_name} not registered");
        assert!(types.get(type_name).unwrap().properties.iter().any(|p| {
            p.name != "__kabi" && !p.name.is_empty()
        }));
    }
    let internal = types
        .get("ClippingWrapperRectangleInternal")
        .expect("ClippingWrapperRectangleInternal registered");
    for prop in ["__implicitWidthInternal", "__implicitHeightInternal", "contentItem"] {
        assert!(
            internal.properties.iter().any(|p| p.name == prop),
            "ClippingWrapperRectangleInternal missing {prop}"
        );
    }
    assert!(internal.properties.iter().any(|p| p.name == "contentItem" && p.readonly));
}

#[test]
fn runtime_types_are_matrix_or_documented_adapters() {
    let runtime = Runtime::new();
    let matrix: BTreeSet<&str> = quickshell_api_types()
        .iter()
        .map(|contract| contract.name)
        .collect();
    let quickshell_extras: BTreeSet<&str> = QUICKSHELL_EXTRA_TYPES.iter().copied().collect();
    let qt_adapters: BTreeSet<&str> = QT_ADAPTER_TYPES.iter().copied().collect();
    assert_eq!(QUICKSHELL_EXTRA_TYPES.len(), 51);
    assert_eq!(QT_ADAPTER_TYPES.len(), 224);
    assert!(
        quickshell_extras.is_disjoint(&qt_adapters),
        "documented extra lists overlap"
    );
    let mut runtime_names = BTreeSet::new();
    for name in runtime.engine().types().names() {
        runtime_names.insert(name);
    }
    let mut undocumented = Vec::new();
    let mut classified = 0usize;
    for name in &runtime_names {
        if matrix.contains(name) || quickshell_extras.contains(name) || qt_adapters.contains(name) {
            classified += 1;
        } else {
            undocumented.push(*name);
        }
    }
    let stale: Vec<&str> = quickshell_extras
        .union(&qt_adapters)
        .copied()
        .filter(|name| !runtime_names.contains(name))
        .collect();
    assert!(
        undocumented.is_empty(),
        "runtime registered types not in matrix or documented adapter allowlist: {undocumented:?}"
    );
    assert!(stale.is_empty(), "documented adapter allowlist has stale types: {stale:?}");
    eprintln!(
        "Runtime type surface: {} total, {} matrix, {} Quickshell extras, {} Qt/QtQuick adapters",
        runtime_names.len(),
        matrix.len(),
        quickshell_extras.len(),
        qt_adapters.len()
    );
    assert_eq!(classified, runtime_names.len());
}

fn collect_object_types(object: &ObjectDecl, out: &mut BTreeSet<String>) {
    if !object.type_name.is_empty() {
        out.insert(object.type_name.clone());
    }
    for property in &object.properties {
        let mut type_name = property.type_name.as_str();
        if let Some(inner) = type_name.strip_prefix("list<").and_then(|rest| rest.strip_suffix('>')) {
            type_name = inner;
        }
        if !type_name.is_empty() {
            out.insert(type_name.to_string());
        }
    }
    for child in &object.children {
        collect_object_types(child, out);
    }
    for component in &object.components {
        collect_object_types(&component.body, out);
    }
    for assignment in &object.assignments {
        collect_value_types(&assignment.value, out);
    }
    for property in &object.properties {
        if let Some(default) = &property.default {
            collect_value_types(default, out);
        }
    }
}

fn collect_value_types(value: &ValueExpr, out: &mut BTreeSet<String>) {
    match value {
        ValueExpr::Object(object) => collect_object_types(object, out),
        ValueExpr::Array(values) => {
            for value in values {
                collect_value_types(value, out);
            }
        }
        ValueExpr::Binding(_) => {}
    }
}

fn module_closure(module: &str, imports: &BTreeMap<String, Vec<String>>) -> BTreeSet<String> {
    let mut seen = BTreeSet::new();
    let mut stack = vec![module.to_string()];
    while let Some(current) = stack.pop() {
        if !seen.insert(current.clone()) {
            continue;
        }
        if let Some(deps) = imports.get(&current) {
            stack.extend(deps.iter().cloned());
        }
    }
    seen
}

fn kabuto_root_for_test() -> Option<PathBuf> {
    if let CorpusRoot::Found(root) = locate_kabuto_root() {
        return Some(root);
    }
    if let Some(home) = std::env::var_os("HOME") {
        for relative in ["Documents/GitHub/kabuto-shell", "Documentos/GitHub/kabuto-shell"] {
            let candidate = PathBuf::from(&home).join(relative);
            if candidate.is_dir() {
                return Some(candidate);
            }
        }
    }
    None
}

fn primitive_type(name: &str) -> bool {
    matches!(
        name,
        "var"
            | "variant"
            | "int"
            | "real"
            | "double"
            | "bool"
            | "string"
            | "color"
            | "url"
            | "alias"
            | "list"
            | "point"
            | "rect"
            | "size"
            | "date"
            | "font"
            | "void"
            | "function"
            | "anchors"
            | "matrix4x4"
            | "vector2d"
            | "vector3d"
            | "vector4d"
            | "quaternion"
    ) || name.starts_with("list<")
}

#[test]
fn kabuto_quickshell_imports_and_types_use_known_surface() {
    let api = fixture();
    let runtime = Runtime::new();
    let runtime_types: BTreeSet<String> = runtime
        .engine()
        .types()
        .names()
        .map(str::to_string)
        .collect();
    let mut module_exports: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    let mut all_fixture_types = BTreeSet::new();
    for (module, entries) in api["modules"].as_object().unwrap() {
        let exports: BTreeSet<String> = entries.as_object().unwrap().keys().cloned().collect();
        all_fixture_types.extend(exports.iter().cloned());
        module_exports.insert(module.clone(), exports);
    }
    let module_imports: BTreeMap<String, Vec<String>> = api["module_imports"]
        .as_object()
        .unwrap()
        .iter()
        .map(|(module, deps)| {
            (
                module.clone(),
                deps.as_array()
                    .unwrap()
                    .iter()
                    .map(|dep| dep.as_str().unwrap().to_string())
                    .collect(),
            )
        })
        .collect();

    let Some(root) = kabuto_root_for_test() else {
        eprintln!("skipping Kabuto surface check: kabuto-shell checkout not found");
        return;
    };
    let files = collect_qml_files(&root, KABUTO_SKIPPED_DIRS).expect("Kabuto corpus readable");
    let local_components: BTreeSet<String> = files
        .iter()
        .filter_map(|file| {
            Path::new(&file.relative)
                .file_stem()
                .and_then(|stem| stem.to_str())
                .map(str::to_string)
        })
        .collect();
    let mut checked_files = 0usize;
    let mut used_fixture_types = BTreeSet::new();
    let mut imported_modules = BTreeSet::new();
    let mut unknown_type_refs = BTreeSet::new();
    for file in &files {
        let document = parse_file(&file.absolute)
            .unwrap_or_else(|error| panic!("{} parse failed: {error}", file.relative));
        let quickshell_imports: Vec<String> = document
            .imports
            .iter()
            .filter(|import| import.uri.starts_with("Quickshell"))
            .map(|import| import.uri.clone())
            .collect();
        let mut visible_types = BTreeSet::new();
        for module in &quickshell_imports {
            assert!(
                module_exports.contains_key(module),
                "{} imports unknown Quickshell module {module}",
                file.relative
            );
            imported_modules.insert(module.clone());
            for visible in module_closure(module, &module_imports) {
                if let Some(exports) = module_exports.get(&visible) {
                    visible_types.extend(exports.iter().cloned());
                }
            }
        }
        let mut inline_components = BTreeSet::new();
        fn collect_inline(object: &ObjectDecl, out: &mut BTreeSet<String>) {
            for component in &object.components {
                out.insert(component.name.clone());
                collect_inline(&component.body, out);
            }
            for child in &object.children {
                collect_inline(child, out);
            }
        }
        collect_inline(&document.root, &mut inline_components);
        let mut referenced = BTreeSet::new();
        collect_object_types(&document.root, &mut referenced);
        for type_name in referenced {
            if primitive_type(&type_name) || type_name.contains('.') {
                continue;
            }
            if local_components.contains(&type_name) || inline_components.contains(&type_name) {
                // Local Kabuto component can shadow an imported type name.
                continue;
            }
            if all_fixture_types.contains(&type_name) {
                used_fixture_types.insert(type_name.clone());
                assert!(
                    visible_types.contains(&type_name) || quickshell_imports.is_empty(),
                    "{} uses Quickshell type {type_name} not exported by imports {quickshell_imports:?}",
                    file.relative
                );
            } else if !runtime_types.contains(&type_name) {
                unknown_type_refs.insert(type_name);
            }
        }
        checked_files += 1;
    }
    eprintln!(
        "Kabuto Quickshell surface: {checked_files} files, {} imported modules, {} fixture types referenced, {} unknown refs",
        imported_modules.len(),
        used_fixture_types.len(),
        unknown_type_refs.len()
    );
    assert!(checked_files > 0);
    assert!(imported_modules.contains("Quickshell"));
    assert!(imported_modules.contains("Quickshell.Widgets"));
    assert!(used_fixture_types.contains("FileView"));
    assert!(used_fixture_types.contains("ClippingRectangle"));
    assert!(
        unknown_type_refs.is_empty(),
        "Kabuto references types outside the known Quickshell/runtime/local surface: {unknown_type_refs:?}"
    );
}

#[test]
fn kabuto_surface_load_has_no_unknown_quickshell_diagnostics() {
    let mut runtime = Runtime::with_config(kani_runtime::RuntimeConfig::isolated());
    let root = runtime
        .load_str(
            r#"
            import QtQuick
            import Quickshell
            import Quickshell.Io
            import Quickshell.Wayland
            import Quickshell.Widgets
            PanelWindow {
                FileView { path: "/tmp/kani-kabuto-surface"; preload: true }
                ClippingRectangle { IconImage { source: "" } }
                WrapperItem { Item {} }
                WlrLayershell { namespace: "kabuto" }
            }
            "#,
        )
        .expect("Kabuto-style Quickshell document loads");
    runtime.engine_mut().flush();
    let diagnostics = runtime.diagnostics();
    let unknown: Vec<String> = diagnostics
        .iter()
        .filter(|diagnostic| {
            diagnostic.message.contains("unknown type")
                || diagnostic.message.contains("Unknown type")
        })
        .map(|diagnostic| diagnostic.message.clone())
        .collect();
    assert!(
        unknown.is_empty(),
        "Kabuto-style load produced unknown type diagnostics: {unknown:?} (root {root:?})"
    );
}
