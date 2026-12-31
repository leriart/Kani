//! Quickshell 0.3.2 API parity matrix pinned as a checked-in fixture.
//!
//! The fixture is generated from the Quickshell 0.3.2 `.qmltypes` metadata
//! and records every exported type plus its properties, signals and methods.
//! This test keeps the matrix reproducible and tracks type/member coverage in
//! the active `kani-runtime` headless engine without touching Qt or a display.

use std::collections::BTreeSet;
use std::path::Path;

use kani_runtime::Runtime;
use serde_json::Value;

fn fixture() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/quickshell-0.3.2-api.json");
    let text = std::fs::read_to_string(&path).expect("API matrix fixture readable");
    serde_json::from_str(&text).expect("API matrix fixture is valid JSON")
}

fn member_name(entry: &str) -> &str {
    entry.trim_end_matches("[]").trim_end_matches('*')
}

fn coverage() -> (usize, usize, usize, usize) {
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
                if properties.contains(member_name(raw.as_str().expect("property name"))) {
                    present_members += 1;
                }
            }
            for raw in info["signals"].as_array().expect("signals") {
                total_members += 1;
                if signals.contains(member_name(raw.as_str().expect("signal name"))) {
                    present_members += 1;
                }
            }
            for raw in info["methods"].as_array().expect("methods") {
                total_members += 1;
                if methods.contains(member_name(raw.as_str().expect("method name"))) {
                    present_members += 1;
                }
            }
        }
    }
    (total_types, present_types, total_members, present_members)
}

#[test]
fn quickshell_api_fixture_is_complete_and_stable() {
    let api = fixture();
    assert_eq!(api["schema_version"], 1);
    assert_eq!(api["quickshell_version"], "0.3.2");
    assert_eq!(api["module_count"], 29);
    assert_eq!(api["type_count"], 145);
    let mut types = 0usize;
    let mut members = 0usize;
    for module in api["modules"].as_object().unwrap().values() {
        for info in module.as_object().unwrap().values() {
            types += 1;
            for kind in ["properties", "signals", "methods"] {
                members += info[kind].as_array().unwrap().len();
            }
        }
    }
    assert_eq!(types, 145);
    assert!(members > 500, "unexpectedly sparse API matrix: {members}");
}

#[test]
fn api_parity_coverage_does_not_regress() {
    let (total_types, present_types, total_members, present_members) = coverage();
    eprintln!(
        "Quickshell 0.3.2 API coverage: types {present_types}/{total_types}, members {present_members}/{total_members}"
    );
    // Baseline measured on the Phase 0 fixture; raise these as phases land.
    assert!(total_types == 145);
    assert!(present_types >= 65, "type coverage regressed: {present_types}/{total_types}");
    assert!(
        present_members >= 381,
        "member coverage regressed: {present_members}/{total_members}"
    );
}

#[test]
#[ignore = "Phase 5 acceptance: every Quickshell 0.3.2 exported type is registered"]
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
