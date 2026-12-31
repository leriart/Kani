# qml-syntax

Pure-Rust declarative QML parser for Kani and Kabuto Shell. It has no Qt,
`cxx-qt` or third-party dependencies (only `std`). It converts a `.qml` file
into a public `Document` AST and keeps JavaScript bindings, handlers and
function bodies as raw source spans for the runtime/compiler stage.

## API

```rust
use qml_syntax::{parse_file, parse_str, ValueExpr};

let document = parse_str(r#"
    pragma ComponentBehavior: Bound
    import QtQuick
    import "lib/viz.js" as Viz

    Item {
        property list<string> names: []
        readonly property string key: [a, b].join("|")

        component Badge: Rectangle { width: 4 }

        enum Mode { Idle = 0, Running = 1 }

        function format(edge: string): real { return edge === "top" ? 3 : 1 }

        onClicked: if (enabled)
            root.activate()
        Keys.onReturnPressed: { root.accept() }
        Component.onCompleted: root.ready = true
        Behavior on width { NumberAnimation { duration: 120 } }
    }
"#)?;

assert_eq!(document.component_behavior(), Some("Bound"));
assert_eq!(document.imports[1].path(), Some("lib/viz.js"));
assert_eq!(document.root.properties[0].list_element_type(), Some("string"));
assert_eq!(document.root.components[0].base_type(), "Rectangle");
assert_eq!(document.root.enum_decl("Mode").unwrap().members.len(), 2);
assert_eq!(document.root.function("format").unwrap().return_type.as_deref(), Some("real"));
# Ok::<(), qml_syntax::Error>(())
```

- `parse_str(&str) -> Result<Document>`, `parse_file(path) -> Result<Document>`,
  `parse_object(&str) -> Result<ObjectDecl>`.
- `Error::Parse(ParseError)` carries 1-based `line`/`column` and `message`;
  `Error::Io` covers read failures.
- `Document { imports, pragmas, root }` and
  `ObjectDecl { type_name, assignments, properties, signals, functions, enums, components, children, line }`
  with helper lookups.
- Versioned binary AST codec: `qml_syntax::codec::{encode, decode}` (`QAST`,
  `AST_FORMAT_VERSION`) used by the runtime disk cache.
- CLI: `cargo run -p qml-syntax -- [--dump] file.qml...` (exits non-zero on
  parse errors).

## Syntax coverage

- Header: `import Module [version] [as Alias]`, path/script/`root:` imports,
  `pragma Singleton`, `pragma ComponentBehavior: Bound`, generic pragmas and
  `//@ pragma ...` directives.
- Nested objects, inline components (`component Name: Base { ... }`),
  properties (`property`, `readonly`, `required`, `default`, `alias`,
  `list<T>` and nested lists), signals, typed/default functions, enums,
  handlers `onX` and attached handlers, grouped assignments (`anchors.*`),
  `Behavior on` and value sources (`NumberAnimation on x`).
- Multiline bindings/arrays/calls, regular expressions, template strings,
  comments, UTF-8 BOM, optional semicolons.

The parser does not resolve types/imports or execute JavaScript.

## Tests and corpus

```sh
cargo test -p qml-syntax
```

- `tests/syntax.rs`: syntax, error positions, BOM, I/O and regression cases.
- `tests/codec.rs`: AST binary codec round-trip and corruption rejection.
- `tests/corpus.rs`: scans Kani QML (excluding `target/`, `dist/`) and
  Kabuto Shell QML (`QML_SYNTAX_KABUTO_ROOT`, default sibling checkout).
  Current result: 389 files, 0 failures.

## Provenance and license

The parser in `src/parser.rs` is adapted from **qmlrs** (`src/parser.rs`,
<https://github.com/arendjr/qmlrs>), Copyright (c) 2026 Arend van Beelen,
MIT License. The MIT notice is preserved in the repository root `NOTICE` and
in the source header. Kani extensions (AST, `list<T>`, inline components,
pragmas, multiline enums, typed functions, codec, CLI, tests and corpus) are
original work under AGPL-3.0-only. See `LICENSE` and `NOTICE`.
