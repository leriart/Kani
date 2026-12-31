use std::path::{Path, PathBuf};

use kani_conformance::corpus::{KABUTO_SKIPPED_DIRS, locate_kabuto_root};
use kani_conformance::inventory::{import_kind, is_handler_name, scan_root, top_entries};
use kani_conformance::CorpusRoot;

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

#[test]
fn fixture_inventory_matches_golden_snapshot() {
    let inventory = scan_root(&fixture("corpus"), "sample-fixture", &[]).expect("fixture readable");
    let actual = inventory.to_json();
    let golden_path = fixture("inventory.golden.json");
    let golden = std::fs::read_to_string(&golden_path).expect("golden snapshot checked in");
    assert_eq!(
        actual.trim_end(),
        golden.trim_end(),
        "inventory snapshot diverged from {}",
        golden_path.display()
    );
}

#[test]
fn inventory_is_deterministic_across_runs() {
    let root = fixture("corpus");
    let first = scan_root(&root, "sample-fixture", &[]).unwrap().to_json();
    let second = scan_root(&root, "sample-fixture", &[]).unwrap().to_json();
    assert_eq!(first, second);
}

#[test]
fn fixture_inventory_extracts_expected_api() {
    let inventory = scan_root(&fixture("corpus"), "sample-fixture", &[]).unwrap();
    assert!(inventory.parse_failures.is_empty());
    assert_eq!(inventory.totals.imports, 8);
    assert_eq!(inventory.imports.by_kind.get("module").copied(), Some(5));
    assert_eq!(inventory.imports.by_kind.get("path").copied(), Some(1));
    assert_eq!(inventory.imports.by_kind.get("script").copied(), Some(1));
    assert_eq!(inventory.imports.by_kind.get("root").copied(), Some(1));

    assert!(inventory.imports.entries.iter().any(|entry| {
        entry.kind == "module"
            && entry.uri == "QtQuick.Controls"
            && entry.version.as_deref() == Some("2.15")
            && entry.qualifier.as_deref() == Some("Controls")
            && entry.count == 1
    }));
    assert!(inventory.imports.entries.iter().any(|entry| {
        entry.kind == "script" && entry.uri == "lib/util.js" && entry.qualifier.as_deref() == Some("Util")
    }));
    assert!(inventory.imports.entries.iter().any(|entry| {
        entry.kind == "root" && entry.uri == "root:theme"
    }));
    assert!(inventory.imports.entries.iter().any(|entry| {
        entry.kind == "path" && entry.uri == "../components"
    }));

    assert_eq!(inventory.base_types.get("Item").copied(), Some(2));
    assert_eq!(inventory.base_types.get("Rectangle").copied(), Some(3));
    assert_eq!(inventory.base_types.get("Text").copied(), Some(1));

    assert_eq!(inventory.properties.total, 7);
    assert_eq!(inventory.properties.aliases, 1);
    assert_eq!(inventory.properties.readonly, 1);
    assert_eq!(inventory.properties.names.get("label").copied(), Some(1));
    assert_eq!(inventory.properties.alias_names.get("label").copied(), Some(1));
    assert_eq!(inventory.properties.types.get("int").copied(), Some(1));
    assert_eq!(inventory.properties.types.get("list<string>").copied(), Some(1));

    assert_eq!(inventory.signals.get("activated").copied(), Some(1));
    assert_eq!(inventory.signals.get("tapped").copied(), Some(1));
    assert_eq!(inventory.functions.get("double").copied(), Some(1));
    assert_eq!(inventory.functions.get("reset").copied(), Some(1));
    assert_eq!(inventory.inline_components.get("Badge").copied(), Some(1));
    assert_eq!(inventory.enums.get("Mode").copied(), Some(1));
    assert_eq!(inventory.pragmas.get("Singleton").copied(), Some(1));

    assert_eq!(inventory.handlers.regular.get("onTextChanged").copied(), Some(1));
    assert_eq!(inventory.handlers.regular.get("onTriggered").copied(), Some(1));
    assert_eq!(inventory.handlers.regular.get("onTapped").copied(), Some(1));
    // Timer { Component.onCompleted; Keys.onPressed }
    assert_eq!(inventory.handlers.attached.get("Component.onCompleted").copied(), Some(1));
    assert_eq!(inventory.handlers.attached.get("Keys.onPressed").copied(), Some(1));
    assert_eq!(inventory.handlers.regular.get("anchors.centerIn"), None);

    let main = &inventory.files["Main.qml"];
    assert_eq!(main.module, ".");
    assert_eq!(main.root_type, "Item");
    let widget = &inventory.files["components/Widget.qml"];
    assert_eq!(widget.module, "components");
    assert_eq!(inventory.modules["components"].file_count, 1);

    // dist/Ignored.qml is excluded by default.
    assert!(!inventory.files.contains_key("dist/Ignored.qml"));
    assert!(inventory.parse_failures.is_empty());
}

#[test]
fn inventory_captures_parse_failures() {
    let inventory = scan_root(&fixture("broken/dist"), "broken-fixture", &[]).unwrap();
    assert_eq!(inventory.files_parsed(), 0);
    assert_eq!(inventory.parse_failures.len(), 1);
    assert_eq!(inventory.parse_failures[0].file, "Broken.qml");
}

#[test]
fn markdown_and_summary_are_stable_and_contain_sections() {
    let inventory = scan_root(&fixture("corpus"), "sample-fixture", &[]).unwrap();
    let markdown_a = inventory.render_markdown(10);
    let markdown_b = scan_root(&fixture("corpus"), "sample-fixture", &[])
        .unwrap()
        .render_markdown(10);
    assert_eq!(markdown_a, markdown_b);
    for heading in [
        "## Summary",
        "## Imports",
        "## Top base types",
        "## Top declared properties",
        "## Top handlers",
        "### Attached handlers",
        "## Per-module counts",
        "## Per-file counts",
    ] {
        assert!(markdown_a.contains(heading), "missing heading {heading}");
    }
    assert!(markdown_a.contains("`Component.onCompleted`"));
    assert!(inventory.render_summary().contains("sample-fixture"));
}

#[test]
fn kabuto_inventory_is_deterministic_when_present() {
    let root = match locate_kabuto_root() {
        CorpusRoot::Found(root) => root,
        CorpusRoot::Missing(path) => {
            eprintln!(
                "skipping kabuto-shell inventory: {} not found (set QML_SYNTAX_KABUTO_ROOT to enable)",
                path.display()
            );
            return;
        }
    };
    let first = scan_root(&root, "kabuto-shell", KABUTO_SKIPPED_DIRS).unwrap();
    let second = scan_root(&root, "kabuto-shell", KABUTO_SKIPPED_DIRS).unwrap();
    assert!(first.parse_failures.is_empty());
    assert!(first.files_parsed() > 0);
    assert_eq!(first.to_json(), second.to_json());
    assert_eq!(first.render_markdown(20), second.render_markdown(20));
}

#[test]
fn import_kind_and_handler_classification() {
    let document = qml_syntax::parse_str(
        r#"
        import QtQuick 2.15
        import "../components"
        import "lib/helper.js" as Helper
        import "root:theme"
        Item { onCompleted: {} anchors.centerIn: parent Layout.fillWidth: true }
        "#,
    )
    .unwrap();
    let kinds: Vec<&str> = document.imports.iter().map(import_kind).collect();
    assert_eq!(kinds, vec!["module", "path", "script", "root"]);
    assert!(is_handler_name("onClicked"));
    assert!(is_handler_name("onAChanged"));
    assert!(is_handler_name("Component.onCompleted"));
    assert!(is_handler_name("Keys.onPressed"));
    assert!(!is_handler_name("anchors.centerIn"));
    assert!(!is_handler_name("Layout.fillWidth"));
    assert!(!is_handler_name("width"));
    assert!(!is_handler_name("on"));
    assert!(!is_handler_name("online"));
}

#[test]
fn top_entries_sorts_by_count_then_name() {
    let mut map = std::collections::BTreeMap::new();
    map.insert("b".to_string(), 2);
    map.insert("a".to_string(), 2);
    map.insert("c".to_string(), 5);
    assert_eq!(top_entries(&map, 2), vec![("c", 5), ("a", 2)]);
}
