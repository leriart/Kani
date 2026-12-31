# qml-runtime

Headless pure-Rust QML runtime for Kani. It has no Qt, `cxx-qt`, display,
Wayland or D-Bus dependency. It provides the dynamic value model, QML object
arena, observable properties, reactive binding graph, AST loader, JavaScript
evaluation (built-in `MiniJs` plus optional QuickJS), persistent AST disk
cache, time-sliced async loaders, timers/animations and a deterministic
harness (`flush()` / `tick()`).

## Features

- **Values and objects (`value.rs`, `object.rs`)**: `QmlValue`
  (`Undefined`, `Null`, `Bool`, `Number`, `String`, `Array`, `Object`, `Map`,
  `Function`), conversions/coercions, `ObjectId` arena, typed properties,
  `readonly`/`required`/alias metadata, signals, handlers, functions, scopes,
  inline components, `TypeRegistry`/`TypeMetadata` and builtin kinds.
- **Reactive bindings (`binding.rs`, `engine.rs`)**: per-binding dependency
  tracking, deduplicated reverse dependencies, dirty queue, fixed-point
  `flush()`, cycle detection with diagnostics, property assignment breaking
  bindings, inspection via `BindingInfo`/`dependencies_of`/`binding_error`.
- **QML loader (`loader.rs`)**: AST loading, ids/lexical scopes, property
  declarations/bindings, grouped assignments (`anchors.*`, `easing.*`,
  `font.*`, `border.*`), `property alias` (bidirectional), inline components,
  component instantiation (`Component.createObject`), `Loader`/`LazyLoader`,
  `Repeater`, `Instantiator`, `ListModel`/`ListElement`, `Variants`, `Scope`,
  `Singleton`, imports (directories, files, `qmldir`, `root:`, `qs.*`, scripts
  with `as Namespace`, singletons), strict rollback and lenient mode.
- **Language/runtime**: `Behavior on`, `NumberAnimation`/`PropertyAnimation`/
  `ColorAnimation`, `SequentialAnimation`/`ParallelAnimation`, `State`/
  `PropertyChanges`/`Transition` (including animation transitions and state
  restoration), `Timer` (pause/restart/triggeredOnStart), `Connections`,
  `Binding`, focus chain/`Keys` dispatch, `TextInput` editing with
  validators/input masks/echo modes, anchors (`fill`, `centerIn`,
  margins/offsets), headless `Row`/`Column`/`Grid`/`RowLayout`/`ColumnLayout`,
  component destruction callbacks and safe object teardown.
- **Models and views**: dynamic `ListModel` roles/mutations, `ListElement`,
  `ObjectModel`/`ScriptModel`, `Repeater`/`Instantiator` with delegate reuse
  and cleanup, headless `ListView`/`GridView` selection, positioning, headers,
  sections and delegate recycling across model changes.
- **JavaScript (`js/`)**: `JsEngine`/`JsHost` boundary. `MiniJs` is the
  deterministic default and covers modern core language features: template
  literals with interpolation, destructuring/spread/rest/defaults,
  getters/setters/computed keys, closures/arrows/`this`, classes/prototypes,
  exceptions (`try`/`catch`/`finally`), regex literals and methods, `Set`/`Map`,
  JSON edge cases, standard built-ins and JS coercions. The `quickjs` feature
  enables a real `rquickjs` backend as an optional oracle/runtime.
- **Persistent QML AST cache (`cache.rs`, `qml-syntax::codec`)**:
  content-hash keyed, versioned binary AST cache (`KQMC`), atomic writes,
  corruption recovery, size/entry eviction, cleanup and stats. Disabled by
  default for in-memory tests; enable with `QmlCacheConfig::at(dir)` or
  `KANI_QML_CACHE=1`/`KANI_QML_CACHE_DIR=...`.
- **Async Loader time-slicing (`async_loader.rs`)**: `Loader.asynchronous` and
  `LazyLoader.activeAsync` advance work under a per-tick budget
  (`EngineConfig.async_budget`, `Engine::set_async_budget`), with `status`,
  `progress`, cancellation and partial-tree cleanup.
- **Native hooks**: custom object creation, native properties/methods/factory,
  singleton/global installation, property listeners, signal dispatch, flush
  and destroy hooks for host integrations.

## Harness example

```rust
use qml_runtime::{Engine, QmlValue};

let mut engine = Engine::new();
let root = engine.load_str(r#"
    import QtQuick
    QtObject {
        id: root
        property int width: 10
        property int doubleWidth: width * 2
        Timer {
            interval: 50; repeat: true; running: true
            onTriggered: root.width += 1
        }
    }
"#)?;

assert_eq!(engine.get_property(root, "doubleWidth")?, QmlValue::Number(20.0));
engine.set_property(root, "width", 21)?;
engine.flush();
assert_eq!(engine.get_property(root, "doubleWidth")?, QmlValue::Number(42.0));
engine.tick(50.0);
# Ok::<(), Box<dyn std::error::Error>>(())
```

Key `Engine` APIs: `new`, `new_lenient`, `with_config`, `with_js_engine`,
`load_str`, `load_file`, `root`, `get_property`, `set_property`, `flush`,
`tick`, `invoke`, `emit_signal`, `destroy_object`,
`create_object_from_component`, `add_binding`, `diagnostics`, `register_type`,
`qml_cache_stats`, `set_async_budget`.

## Tests

```sh
cargo test -p qml-runtime
cargo test -p qml-runtime --features quickjs --test quickjs
```

Suites cover values, reactivity, loading/strict errors, containers/timers,
language features, layouts, real Kani/Kabuto QML fixtures, AST cache
(hit/miss/corruption/invalidation/eviction), async loaders, lifecycle leak
checks (300 create/destroy cycles) and QuickJS integration.

## Known limitations

- `MiniJs` remains a subset of ECMAScript: generators/async, Proxy/Symbol,
  tagged templates, dynamic `import`, JS-only regex backreferences/lookbehind
  and full object identity semantics for `QmlValue::Map` (value-based map)
  are not implemented. QuickJS is optional and closures cannot be stored
  across the generic `QmlValue::Function` boundary.
- `ListView`/`GridView` are headless layout models (no rendering or
  virtualisation; `cacheBuffer` is exposed but all delegates instantiate).
- `property alias` to objects is read-only; niche QML/QtQuick visual types and
  `Loader` progress callbacks are limited.
- Cache stores parsed AST only (not JS bytecode) and remains versioned to the
  parser format.
- Async work units are parse + per-object instantiation; custom inline roots
  still fall back to synchronous subtree instantiation.
- `load_str`/`load_file` do not automatically destroy the previous root; call
  `destroy_object(old_root)` when replacing documents explicitly.

## License

AGPL-3.0-only. See root `LICENSE` and `NOTICE` (including the MIT attribution
for the qmlrs parser seed used by `qml-syntax`).
