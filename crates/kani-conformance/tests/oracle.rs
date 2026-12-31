use kani_conformance::oracle::{
    DifferenceKind, OracleCase, ORACLE_SCHEMA_VERSION, OracleDiffConfig, OracleSnapshot,
    RuntimeOracle, RustRuntimeOracle, compare_snapshots,
};

const CASE: &str = r#"
import QtQuick
Item {
    property int width2: 21
    property string label: "kani"
    property var items: [1, 2, "three"]
    function greet(name) { return "hi " + name }
}
"#;

#[test]
fn rust_oracle_produces_deterministic_json_snapshot() {
    let case = OracleCase::new("basic", CASE);
    let mut oracle = RustRuntimeOracle::new();
    let first = oracle.run(&case).expect("oracle run");
    let second = oracle.run(&case).expect("oracle run");
    assert_eq!(first.schema_version, ORACLE_SCHEMA_VERSION);
    assert_eq!(first.case_id, "basic");
    assert_eq!(first.root_type.as_deref(), Some("Item"));
    assert_eq!(first.root_properties.get("width2").map(|v| format!("{v:?}")), Some("Number(21.0)".to_string()));
    assert_eq!(first.root_functions, vec!["greet".to_string()]);
    assert!(first.object_count >= 1);
    assert_eq!(first.to_json(), second.to_json());

    let roundtrip = OracleSnapshot::from_json(&first.to_json()).expect("snapshot JSON round-trip");
    assert_eq!(first, roundtrip);
}

#[test]
fn identical_snapshots_match() {
    let case = OracleCase::new("self", CASE);
    let snapshot = RustRuntimeOracle::new().run(&case).unwrap();
    let diff = compare_snapshots(&snapshot, &snapshot, &OracleDiffConfig::default());
    assert!(diff.matched(), "{:?}", diff.differences);
}

#[test]
fn diff_reports_root_type_property_function_and_object_count() {
    let case = OracleCase::new("case", CASE);
    let expected = RustRuntimeOracle::new().run(&case).unwrap();
    let mut actual = expected.clone();
    actual.root_type = Some("Rectangle".to_string());
    actual
        .root_properties
        .insert("label".to_string(), kani_conformance::oracle::OracleValue::String("changed".to_string()));
    actual.root_properties.remove("width2");
    actual.root_functions.clear();
    actual.object_count += 1;

    let diff = compare_snapshots(&expected, &actual, &OracleDiffConfig::default());
    assert!(!diff.matched());
    let kinds: Vec<DifferenceKind> = diff.differences.iter().map(|d| d.kind).collect();
    assert!(kinds.contains(&DifferenceKind::RootType));
    assert!(kinds.contains(&DifferenceKind::PropertyValue));
    assert!(kinds.contains(&DifferenceKind::PropertyMissing));
    assert!(kinds.contains(&DifferenceKind::FunctionMissing));
    assert!(kinds.contains(&DifferenceKind::ObjectCount));
}

#[test]
fn diff_can_filter_properties_and_ignore_service_diagnostics() {
    let mut expected = OracleSnapshot {
        schema_version: ORACLE_SCHEMA_VERSION,
        case_id: "filtered".to_string(),
        root_type: Some("Item".to_string()),
        root_properties: Default::default(),
        root_functions: vec![],
        object_types: Default::default(),
        object_count: 1,
        diagnostics: vec![kani_conformance::oracle::OracleDiagnostic {
            severity: "error".to_string(),
            message: "unknown type Quickshell.Service".to_string(),
        }],
    };
    expected.root_properties.insert(
        "ignored".to_string(),
        kani_conformance::oracle::OracleValue::Bool(true),
    );
    let mut actual = expected.clone();
    actual.diagnostics.clear();
    actual.root_properties.insert(
        "extra".to_string(),
        kani_conformance::oracle::OracleValue::Bool(false),
    );

    let config = OracleDiffConfig {
        properties: Some(vec!["ignored".to_string()]),
        ignore_diagnostics_containing: vec!["Quickshell".to_string()],
        ignore_extra_properties: true,
    };
    let diff = compare_snapshots(&expected, &actual, &config);
    assert!(diff.matched(), "{:?}", diff.differences);

    let strict = OracleDiffConfig {
        properties: None,
        ignore_extra_properties: false,
        ..config
    };
    let diff = compare_snapshots(&expected, &actual, &strict);
    assert!(diff
        .differences
        .iter()
        .any(|difference| difference.kind == DifferenceKind::PropertyExtra));
}

#[test]
fn oracle_handles_non_finite_numbers_without_invalid_json() {
    let case = OracleCase::new(
        "non-finite",
        r#"Item { property real bad: Number("not-a-number") }"#,
    );
    let snapshot = RustRuntimeOracle::new().run(&case).unwrap();
    let json = snapshot.to_json();
    let parsed: serde_json::Value = serde_json::from_str(&json).expect("valid JSON");
    assert_eq!(parsed["case_id"], "non-finite");
}
