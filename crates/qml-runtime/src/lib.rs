//! Headless pure-Rust QML runtime for Kani.
//!
//! The crate provides a small object model, reactive property bindings,
//! a minimal JavaScript subset interpreter and a loader from [`qml_syntax`]
//! ASTs. It has no Qt dependency and never opens a display; it is intended as
//! the testable foundation for the full Kani QML interpreter.
//!
//! # Example
//!
//! ```
//! use qml_runtime::{Engine, QmlValue};
//!
//! let mut engine = Engine::new();
//! let root = engine
//!     .load_str(
//!         r#"
//!         import QtQuick
//!         QtObject {
//!             property int width: 10
//!             property int doubleWidth: width * 2
//!         }
//!         "#,
//!     )
//!     .unwrap();
//! assert_eq!(engine.get_property(root, "doubleWidth").unwrap(), QmlValue::Number(20.0));
//! engine.set_property(root, "width", 21).unwrap();
//! engine.flush();
//! assert_eq!(engine.get_property(root, "doubleWidth").unwrap(), QmlValue::Number(42.0));
//! ```

pub mod binding;
pub(crate) mod async_loader;
pub mod cache;
pub mod engine;
pub mod input;
pub mod fast_hash;
pub(crate) mod geometry;
pub mod error;
pub mod js;
pub mod loader;
pub mod object;
pub mod profile;
pub mod states;
pub mod trace;
pub mod value;

pub use binding::{Binding, BindingId, BindingInfo, BindingState};
pub use cache::{
    QmlCacheConfig, QmlCacheStats, QML_CACHE_FORMAT_VERSION,
};
pub use engine::{
    Engine, EngineConfig, KeyEvent, NativeDestroyHook, NativeFactory, NativeFlushHook, NativeFunction,
    QmlLoadStats,
    NativeGlobalDestroyHook, NativeMethod, NativePropertyListener, NativeSignalHook,
    KEY_BACKSPACE, KEY_BACKTAB, KEY_DELETE, KEY_DOWN, KEY_END, KEY_ENTER, KEY_ESCAPE, KEY_HOME,
    KEY_LEFT, KEY_RETURN, KEY_RIGHT, KEY_SPACE, KEY_TAB, KEY_UP,
};
pub use error::{Diagnostic, LoadError, RuntimeError, Severity};
pub use js::{FunctionInfo, JsEngine, JsError, JsFlow, JsHost, MiniJs};
#[cfg(feature = "quickjs")]
pub use js::QuickJs;
pub use object::{
    BuiltinKind, FunctionDef, Handler, MethodMeta, ObjectId, Property, PropertyId, PropertyMeta, QmlObject,
    ScopeData, ScopeId, SignalDef, SignalMeta, TypeMetadata, TypeRegistry,
};
pub use trace::{StartupTracer, TRACE_ENV};
pub use input::{InputModifiers, PointerButton};
pub use value::{FunctionRef, QmlValue};
