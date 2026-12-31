//! Reproducible QML API inventory built from the `qml-syntax` AST.
//!
//! The inventory deliberately excludes timestamps and absolute paths so
//! scanning the same corpus twice yields byte-identical JSON and Markdown.

use std::collections::BTreeMap;
use std::path::Path;

use qml_syntax::{
    Assignment, Document, Import, ObjectDecl, PropertyDeclaration, ValueExpr,
};
use serde::{Deserialize, Serialize};

use crate::corpus::{ParseFailure, collect_qml_files};

/// Version of the inventory schema. Bump on breaking JSON changes.
pub const INVENTORY_SCHEMA_VERSION: u32 = 1;

/// Kind of a QML import.
pub const IMPORT_MODULE: &str = "module";
pub const IMPORT_PATH: &str = "path";
pub const IMPORT_SCRIPT: &str = "script";
pub const IMPORT_ROOT: &str = "root";

/// Aggregate counters for a file, a module and the whole corpus.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Counts {
    pub imports: usize,
    pub objects: usize,
    /// Base type usages (root object, children, inline components, nested
    /// objects in assignments/defaults).
    pub base_types: usize,
    pub declared_properties: usize,
    pub aliases: usize,
    pub signals: usize,
    pub functions: usize,
    pub handlers: usize,
    pub attached_handlers: usize,
    pub enums: usize,
    pub inline_components: usize,
    pub pragmas: usize,
}

impl Counts {
    pub fn add_assign(&mut self, other: &Counts) {
        self.imports += other.imports;
        self.objects += other.objects;
        self.base_types += other.base_types;
        self.declared_properties += other.declared_properties;
        self.aliases += other.aliases;
        self.signals += other.signals;
        self.functions += other.functions;
        self.handlers += other.handlers;
        self.attached_handlers += other.attached_handlers;
        self.enums += other.enums;
        self.inline_components += other.inline_components;
        self.pragmas += other.pragmas;
    }
}

/// Per-file summary stored in the inventory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileStats {
    pub module: String,
    pub root_type: String,
    pub counts: Counts,
}

/// Counters aggregated per module directory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleStats {
    pub file_count: usize,
    pub counts: Counts,
}

/// One grouped import entry.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportEntry {
    /// One of `module`, `path`, `script`, `root`.
    pub kind: String,
    /// Module URI or quoted import path.
    pub uri: String,
    pub version: Option<String>,
    pub qualifier: Option<String>,
    pub count: usize,
}

/// Complete import usage summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportInventory {
    pub total: usize,
    /// Totals split by import kind (`module`, `path`, `script`, `root`).
    pub by_kind: BTreeMap<String, usize>,
    /// Grouped entries sorted by (kind, uri, version, qualifier).
    pub entries: Vec<ImportEntry>,
}

/// Declared property and alias usage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PropertyInventory {
    pub total: usize,
    pub aliases: usize,
    pub readonly: usize,
    pub required: usize,
    pub default_property: usize,
    /// Property names across all declarations.
    pub names: BTreeMap<String, usize>,
    /// Declared type names (`int`, `string`, `list<QtObject>`, `alias`, ...).
    pub types: BTreeMap<String, usize>,
    /// Names of `property alias` declarations.
    pub alias_names: BTreeMap<String, usize>,
}

/// Signal handler usage, split between regular `onX` and attached
/// `Type.onX` handlers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandlerInventory {
    pub total: usize,
    pub regular: BTreeMap<String, usize>,
    pub attached: BTreeMap<String, usize>,
}

/// Complete API inventory for a corpus.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApiInventory {
    pub schema_version: u32,
    pub label: String,
    pub totals: Counts,
    pub parse_failures: Vec<ParseFailure>,
    pub modules: BTreeMap<String, ModuleStats>,
    pub files: BTreeMap<String, FileStats>,
    pub imports: ImportInventory,
    pub base_types: BTreeMap<String, usize>,
    pub properties: PropertyInventory,
    pub signals: BTreeMap<String, usize>,
    pub functions: BTreeMap<String, usize>,
    pub handlers: HandlerInventory,
    pub enums: BTreeMap<String, usize>,
    pub inline_components: BTreeMap<String, usize>,
    pub pragmas: BTreeMap<String, usize>,
}

#[derive(Default)]
struct Builder {
    totals: Counts,
    modules: BTreeMap<String, ModuleStats>,
    files: BTreeMap<String, FileStats>,
    parse_failures: Vec<ParseFailure>,
    imports: BTreeMap<(String, String, Option<String>, Option<String>), usize>,
    import_kinds: BTreeMap<String, usize>,
    base_types: BTreeMap<String, usize>,
    property_names: BTreeMap<String, usize>,
    property_types: BTreeMap<String, usize>,
    alias_names: BTreeMap<String, usize>,
    aliases: usize,
    readonly: usize,
    required: usize,
    default_property: usize,
    signals: BTreeMap<String, usize>,
    functions: BTreeMap<String, usize>,
    handlers_regular: BTreeMap<String, usize>,
    handlers_attached: BTreeMap<String, usize>,
    enums: BTreeMap<String, usize>,
    inline_components: BTreeMap<String, usize>,
    pragmas: BTreeMap<String, usize>,
}

/// Scan every `.qml` file under `root` and build a deterministic inventory.
///
/// `label` is stored in the inventory and should not depend on a machine path
/// (for example `"kabuto-shell"`). `extra_skipped` names directories to skip in
/// addition to [`crate::corpus::DEFAULT_SKIPPED_DIRS`].
pub fn scan_root(
    root: &Path,
    label: &str,
    extra_skipped: &[&str],
) -> std::io::Result<ApiInventory> {
    let files = collect_qml_files(root, extra_skipped)?;
    let mut builder = Builder::default();
    for kind in [IMPORT_MODULE, IMPORT_PATH, IMPORT_SCRIPT, IMPORT_ROOT] {
        builder.import_kinds.insert(kind.to_string(), 0);
    }

    for file in &files {
        match qml_syntax::parse_file(&file.absolute) {
            Ok(document) => {
                let module = module_of(&file.relative);
                let mut file_counts = Counts::default();
                analyze_document(&document, &mut builder, &mut file_counts);

                let stats = FileStats {
                    module: module.clone(),
                    root_type: document.root.type_name.clone(),
                    counts: file_counts,
                };
                builder.totals.add_assign(&file_counts);

                let module_entry = builder
                    .modules
                    .entry(module)
                    .or_insert_with(|| ModuleStats {
                        file_count: 0,
                        counts: Counts::default(),
                    });
                module_entry.file_count += 1;
                module_entry.counts.add_assign(&file_counts);
                builder.files.insert(file.relative.clone(), stats);
            }
            Err(error) => builder.parse_failures.push(ParseFailure {
                file: file.relative.clone(),
                error: error.to_string(),
            }),
        }
    }

    builder.parse_failures.sort_by(|a, b| a.file.cmp(&b.file));

    let total_imports: usize = builder.import_kinds.values().sum();
    let entries = builder
        .imports
        .into_iter()
        .map(|((kind, uri, version, qualifier), count)| ImportEntry {
            kind,
            uri,
            version,
            qualifier,
            count,
        })
        .collect();

    let total_properties: usize = builder.property_names.values().sum();
    let total_handlers: usize = builder.handlers_regular.values().sum::<usize>()
        + builder.handlers_attached.values().sum::<usize>();

    Ok(ApiInventory {
        schema_version: INVENTORY_SCHEMA_VERSION,
        label: label.to_string(),
        totals: builder.totals,
        parse_failures: builder.parse_failures,
        modules: builder.modules,
        files: builder.files,
        imports: ImportInventory {
            total: total_imports,
            by_kind: builder.import_kinds,
            entries,
        },
        base_types: builder.base_types,
        properties: PropertyInventory {
            total: total_properties,
            aliases: builder.aliases,
            readonly: builder.readonly,
            required: builder.required,
            default_property: builder.default_property,
            names: builder.property_names,
            types: builder.property_types,
            alias_names: builder.alias_names,
        },
        signals: builder.signals,
        functions: builder.functions,
        handlers: HandlerInventory {
            total: total_handlers,
            regular: builder.handlers_regular,
            attached: builder.handlers_attached,
        },
        enums: builder.enums,
        inline_components: builder.inline_components,
        pragmas: builder.pragmas,
    })
}

/// Module key: the relative parent directory of a file (`"."` for root files).
pub fn module_of(relative: &str) -> String {
    match relative.rsplit_once('/') {
        Some((parent, _)) => parent.to_string(),
        None => ".".to_string(),
    }
}

/// Classify an import kind.
pub fn import_kind(import: &Import) -> &'static str {
    if !import.is_file {
        IMPORT_MODULE
    } else if import.uri.starts_with("root:") {
        IMPORT_ROOT
    } else if import.uri.ends_with(".js") || import.uri.ends_with(".mjs") {
        IMPORT_SCRIPT
    } else {
        IMPORT_PATH
    }
}

/// Whether an assignment name is a signal handler.
///
/// Matches `onClicked`, `onWidthChanged` and attached handlers such as
/// `Component.onCompleted` or `Keys.onPressed`. Grouped properties like
/// `anchors.centerIn` and attached properties like `Layout.fillWidth` are not
/// handlers.
pub fn is_handler_name(name: &str) -> bool {
    if let Some(rest) = name.strip_prefix("on") {
        if rest.chars().next().is_some_and(|ch| ch.is_ascii_uppercase()) {
            return true;
        }
    }
    if let Some((_prefix, last)) = name.rsplit_once('.') {
        if let Some(rest) = last.strip_prefix("on") {
            if rest.chars().next().is_some_and(|ch| ch.is_ascii_uppercase()) {
                return true;
            }
        }
    }
    false
}

fn is_attached_handler_name(name: &str) -> bool {
    is_handler_name(name) && name.contains('.')
}

fn bump(map: &mut BTreeMap<String, usize>, key: &str) {
    *map.entry(key.to_string()).or_insert(0) += 1;
}

fn analyze_document(document: &Document, builder: &mut Builder, counts: &mut Counts) {
    counts.imports += document.imports.len();
    for import in &document.imports {
        let kind = import_kind(import).to_string();
        *builder.import_kinds.entry(kind.clone()).or_insert(0) += 1;
        let key = (
            kind,
            import.uri.clone(),
            import.version.clone(),
            import.qualifier.clone(),
        );
        *builder.imports.entry(key).or_insert(0) += 1;
    }

    for pragma in &document.pragmas {
        counts.pragmas += 1;
        bump(&mut builder.pragmas, &pragma.name);
    }

    visit_object(&document.root, builder, counts);
}

fn visit_object(decl: &ObjectDecl, builder: &mut Builder, counts: &mut Counts) {
    counts.objects += 1;
    counts.base_types += 1;
    bump(&mut builder.base_types, &decl.type_name);

    for property in &decl.properties {
        visit_property(property, builder, counts);
    }

    for signal in &decl.signals {
        counts.signals += 1;
        bump(&mut builder.signals, &signal.name);
    }

    for function in &decl.functions {
        counts.functions += 1;
        bump(&mut builder.functions, &function.name);
    }

    for enum_decl in &decl.enums {
        counts.enums += 1;
        bump(&mut builder.enums, &enum_decl.name);
    }

    for component in &decl.components {
        counts.inline_components += 1;
        bump(&mut builder.inline_components, &component.name);
        visit_object(&component.body, builder, counts);
    }

    for assignment in &decl.assignments {
        visit_assignment(assignment, builder, counts);
    }

    for child in &decl.children {
        visit_object(child, builder, counts);
    }
}

fn visit_property(
    property: &PropertyDeclaration,
    builder: &mut Builder,
    counts: &mut Counts,
) {
    counts.declared_properties += 1;
    bump(&mut builder.property_names, &property.name);
    bump(&mut builder.property_types, &property.type_name);
    if property.kind == qml_syntax::PropertyKind::Alias || property.type_name == "alias" {
        counts.aliases += 1;
        builder.aliases += 1;
        bump(&mut builder.alias_names, &property.name);
    }
    if property.readonly {
        builder.readonly += 1;
    }
    if property.required {
        builder.required += 1;
    }
    if property.is_default {
        builder.default_property += 1;
    }
    if let Some(default) = &property.default {
        visit_value_expr(default, builder, counts);
    }
}

fn visit_assignment(
    assignment: &Assignment,
    builder: &mut Builder,
    counts: &mut Counts,
) {
    if is_handler_name(&assignment.name) {
        counts.handlers += 1;
        if is_attached_handler_name(&assignment.name) {
            counts.attached_handlers += 1;
            bump(&mut builder.handlers_attached, &assignment.name);
        } else {
            bump(&mut builder.handlers_regular, &assignment.name);
        }
    }
    visit_value_expr(&assignment.value, builder, counts);
}

fn visit_value_expr(value: &ValueExpr, builder: &mut Builder, counts: &mut Counts) {
    match value {
        ValueExpr::Binding(_) => {}
        ValueExpr::Object(object) => visit_object(object, builder, counts),
        ValueExpr::Array(items) => {
            for item in items {
                visit_value_expr(item, builder, counts);
            }
        }
    }
}

impl ApiInventory {
    /// Deterministic pretty-printed JSON.
    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).expect("inventory is always serializable")
    }

    /// Number of unique base type names.
    pub fn unique_base_types(&self) -> usize {
        self.base_types.len()
    }

    /// Number of files that parsed successfully.
    pub fn files_parsed(&self) -> usize {
        self.files.len()
    }

    /// Render the human summary used by the CLI and the Markdown document.
    pub fn render_summary(&self) -> String {
        let mut out = String::new();
        out.push_str(&format!(
            "QML API inventory for {}: {} files parsed, {} parse failures\n",
            self.label,
            self.files_parsed(),
            self.parse_failures.len()
        ));
        out.push_str(&format!(
            "  imports: {} ({} kinds) | base types: {} ({} unique)\n",
            self.totals.imports,
            self.imports.by_kind.len(),
            self.totals.base_types,
            self.unique_base_types()
        ));
        out.push_str(&format!(
            "  properties: {} ({} aliases) | signals: {} | functions: {}\n",
            self.totals.declared_properties,
            self.properties.aliases,
            self.totals.signals,
            self.totals.functions
        ));
        out.push_str(&format!(
            "  handlers: {} ({} attached) | enums: {} | inline components: {} | pragmas: {}\n",
            self.handlers.total,
            self.totals.attached_handlers,
            self.totals.enums,
            self.totals.inline_components,
            self.totals.pragmas
        ));
        out.push_str(&format!("  modules: {}\n", self.modules.len()));
        for (name, count) in top_entries(&self.base_types, 8) {
            out.push_str(&format!("    type {name}: {count}\n"));
        }
        for (name, count) in top_entries(&self.properties.names, 8) {
            out.push_str(&format!("    property {name}: {count}\n"));
        }
        for (name, count) in top_entries(&self.handlers.regular, 8) {
            out.push_str(&format!("    handler {name}: {count}\n"));
        }
        out
    }

    /// Render the generated API inventory Markdown document.
    pub fn render_markdown(&self, top_n: usize) -> String {
        let mut out = String::new();
        out.push_str("# QML API Inventory — Kabuto Shell corpus\n\n");
        out.push_str(
            "> Generated by `cargo run -p kani-conformance -- inventory --write-doc <FILE>`.\n\
             > Do not edit by hand: rerun the command after corpus changes.\n\n",
        );
        out.push_str(&format!("Corpus label: `{}`\n\n", self.label));
        out.push_str("## Summary\n\n");
        out.push_str("| Metric | Count |\n|---|---:|\n");
        out.push_str(&format!("| Files parsed | {} |\n", self.files_parsed()));
        out.push_str(&format!(
            "| Parse failures | {} |\n",
            self.parse_failures.len()
        ));
        out.push_str(&format!("| Modules (directories) | {} |\n", self.modules.len()));
        out.push_str(&format!("| Import statements | {} |\n", self.totals.imports));
        out.push_str(&format!("| Base type usages | {} |\n", self.totals.base_types));
        out.push_str(&format!("| Unique base types | {} |\n", self.unique_base_types()));
        out.push_str(&format!(
            "| Declared properties | {} ({} aliases) |\n",
            self.totals.declared_properties, self.properties.aliases
        ));
        out.push_str(&format!("| Signals declared | {} |\n", self.totals.signals));
        out.push_str(&format!("| Functions declared | {} |\n", self.totals.functions));
        out.push_str(&format!(
            "| Handlers | {} ({} attached) |\n",
            self.handlers.total, self.totals.attached_handlers
        ));
        out.push_str(&format!("| Enums declared | {} |\n", self.totals.enums));
        out.push_str(&format!(
            "| Inline components | {} |\n",
            self.totals.inline_components
        ));
        out.push_str(&format!("| Pragmas | {} |\n\n", self.totals.pragmas));

        if !self.parse_failures.is_empty() {
            out.push_str("## Parse failures\n\n");
            for failure in &self.parse_failures {
                out.push_str(&format!("- `{}`: {}\n", failure.file, failure.error));
            }
            out.push('\n');
        }

        out.push_str("## Imports\n\n");
        out.push_str("| Kind | Count |\n|---|---:|\n");
        for (kind, count) in &self.imports.by_kind {
            out.push_str(&format!("| {kind} | {count} |\n"));
        }
        out.push('\n');
        out.push_str("### Import summary\n\n");
        out.push_str("| Kind | URI / path | Version | Alias | Uses |\n|---|---|---|---|---:|\n");
        for entry in &self.imports.entries {
            out.push_str(&format!(
                "| {} | `{}` | {} | {} | {} |\n",
                entry.kind,
                escape_md(&entry.uri),
                entry.version.as_deref().unwrap_or("—"),
                entry
                    .qualifier
                    .as_deref()
                    .map(|alias| format!("`{alias}`"))
                    .unwrap_or_else(|| "—".to_string()),
                entry.count
            ));
        }
        out.push('\n');

        out.push_str(&format!("## Top base types (top {top_n})\n\n"));
        out.push_str("| Type | Usages |\n|---|---:|\n");
        for (name, count) in top_entries(&self.base_types, top_n) {
            out.push_str(&format!("| `{name}` | {count} |\n"));
        }
        out.push('\n');

        out.push_str(&format!("## Top declared properties (top {top_n})\n\n"));
        out.push_str("| Property | Declarations |\n|---|---:|\n");
        for (name, count) in top_entries(&self.properties.names, top_n) {
            out.push_str(&format!("| `{name}` | {count} |\n"));
        }
        out.push('\n');
        out.push_str("Property type distribution:\n\n");
        out.push_str("| Type | Declarations |\n|---|---:|\n");
        for (name, count) in top_entries(&self.properties.types, top_n) {
            out.push_str(&format!("| `{name}` | {count} |\n"));
        }
        out.push('\n');

        out.push_str(&format!("## Top handlers (top {top_n})\n\n"));
        out.push_str("| Handler | Occurrences |\n|---|---:|\n");
        for (name, count) in top_entries(&self.handlers.regular, top_n) {
            out.push_str(&format!("| `{name}` | {count} |\n"));
        }
        out.push('\n');
        out.push_str("### Attached handlers\n\n");
        if self.handlers.attached.is_empty() {
            out.push_str("_None._\n\n");
        } else {
            out.push_str("| Handler | Occurrences |\n|---|---:|\n");
            for (name, count) in top_entries(&self.handlers.attached, self.handlers.attached.len()) {
                out.push_str(&format!("| `{name}` | {count} |\n"));
            }
            out.push('\n');
        }

        out.push_str("## Declared signals and functions\n\n");
        out.push_str(&format!(
            "Unique signal names: {}, unique function names: {}.\n\n",
            self.signals.len(),
            self.functions.len()
        ));
        out.push_str("| Signal | Declarations |\n|---|---:|\n");
        for (name, count) in top_entries(&self.signals, top_n.min(15)) {
            out.push_str(&format!("| `{name}` | {count} |\n"));
        }
        out.push('\n');
        out.push_str("| Function | Declarations |\n|---|---:|\n");
        for (name, count) in top_entries(&self.functions, top_n.min(15)) {
            out.push_str(&format!("| `{name}` | {count} |\n"));
        }
        out.push('\n');

        out.push_str("## Enums and inline components\n\n");
        out.push_str(&format!(
            "Enums: {} declarations ({} unique names); inline components: {} declarations ({} unique names).\n\n",
            self.totals.enums,
            self.enums.len(),
            self.totals.inline_components,
            self.inline_components.len()
        ));
        if !self.enums.is_empty() {
            out.push_str("| Enum | Declarations |\n|---|---:|\n");
            for (name, count) in top_entries(&self.enums, self.enums.len()) {
                out.push_str(&format!("| `{name}` | {count} |\n"));
            }
            out.push('\n');
        }
        if !self.inline_components.is_empty() {
            out.push_str("| Inline component | Declarations |\n|---|---:|\n");
            for (name, count) in top_entries(&self.inline_components, self.inline_components.len()) {
                out.push_str(&format!("| `{name}` | {count} |\n"));
            }
            out.push('\n');
        }

        out.push_str("## Per-module counts\n\n");
        out.push_str("| Module | Files | Imports | Base types | Props (aliases) | Signals | Functions | Handlers (attached) | Enums | Components |\n|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|\n");
        for (module, stats) in &self.modules {
            let c = &stats.counts;
            out.push_str(&format!(
                "| `{}` | {} | {} | {} | {} ({}) | {} | {} | {} ({}) | {} | {} |\n",
                module,
                stats.file_count,
                c.imports,
                c.base_types,
                c.declared_properties,
                c.aliases,
                c.signals,
                c.functions,
                c.handlers,
                c.attached_handlers,
                c.enums,
                c.inline_components
            ));
        }
        out.push('\n');

        out.push_str("## Per-file counts\n\n");
        out.push_str("| File | Module | Root | Imports | Base types | Props (aliases) | Signals | Functions | Handlers (attached) | Enums | Components |\n|---|---|---|---:|---:|---:|---:|---:|---:|---:|---:|\n");
        for (file, stats) in &self.files {
            let c = &stats.counts;
            out.push_str(&format!(
                "| `{}` | `{}` | `{}` | {} | {} | {} ({}) | {} | {} | {} ({}) | {} | {} |\n",
                escape_md(file),
                stats.module,
                stats.root_type,
                c.imports,
                c.base_types,
                c.declared_properties,
                c.aliases,
                c.signals,
                c.functions,
                c.handlers,
                c.attached_handlers,
                c.enums,
                c.inline_components
            ));
        }
        out.push('\n');
        out
    }
}

fn escape_md(value: &str) -> String {
    value.replace('|', "\\|")
}

/// Entries sorted by descending count, then ascending name.
pub fn top_entries<'a>(
    map: &'a BTreeMap<String, usize>,
    limit: usize,
) -> Vec<(&'a str, usize)> {
    let mut entries: Vec<(&str, usize)> =
        map.iter().map(|(name, count)| (name.as_str(), *count)).collect();
    entries.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    entries.truncate(limit);
    entries
}
