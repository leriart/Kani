//! Scripting abstraction: the engine talks to a JS evaluator through
//! [`JsEngine`], and the evaluator reads/writes QML through [`JsHost`].
//!
//! The default implementation is [`MiniJs`], a small self-contained
//! interpreter covering the expression/statement subset needed by declarative
//! bindings, signal handlers and simple functions. A future milestone can add a
//! QuickJS-backed implementation of the same trait without changing the
//! object model or the binding graph.

mod mini;
mod regex;
#[cfg(feature = "quickjs")]
mod quickjs;

use std::fmt;
use std::rc::Rc;

use crate::object::ObjectId;
use crate::value::QmlValue;

pub use mini::MiniJs;
#[cfg(feature = "quickjs")]
pub use quickjs::QuickJs;

/// Error from the script evaluator.
#[derive(Debug, Clone, PartialEq)]
pub struct JsError {
    pub message: String,
    pub line: Option<usize>,
}

impl JsError {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            line: None,
        }
    }

    pub fn at_line(mut self, line: usize) -> Self {
        self.line = Some(line);
        self
    }
}

impl fmt::Display for JsError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.line {
            Some(line) => write!(f, "line {line}: {}", self.message),
            None => f.write_str(&self.message),
        }
    }
}

impl std::error::Error for JsError {}

/// Completion of a script block.
#[derive(Debug, Clone, PartialEq)]
pub enum JsFlow {
    Normal(QmlValue),
    Return(QmlValue),
    Break,
    Continue,
}

impl JsFlow {
    pub fn into_value(self) -> Result<QmlValue, JsError> {
        match self {
            Self::Normal(value) | Self::Return(value) => Ok(value),
            Self::Break => Err(JsError::new("'break' outside a loop")),
            Self::Continue => Err(JsError::new("'continue' outside a loop")),
        }
    }
}

/// Metadata needed to execute a QML function.
#[derive(Debug, Clone, PartialEq)]
pub struct FunctionInfo {
    pub owner: ObjectId,
    pub name: String,
    pub params: Vec<String>,
    pub body: Rc<str>,
}

/// Host services exposed to the script evaluator.
pub trait JsHost {
    /// Read a property; during binding evaluation the host records it as a
    /// dependency.
    fn read_property(&mut self, object: ObjectId, name: &str) -> Option<QmlValue>;

    /// Assign a property from script (breaks bindings, enforces read-only).
    fn write_property(
        &mut self,
        object: ObjectId,
        name: &str,
        value: QmlValue,
    ) -> Result<(), JsError>;

    /// Resolve an unqualified identifier in the current component scope.
    fn lookup_identifier(&mut self, name: &str) -> Option<QmlValue>;

    /// Assign an unqualified identifier in the current component scope.
    fn write_identifier(&mut self, name: &str, value: QmlValue) -> Result<(), JsError>;

    /// Current object on the evaluation scope stack, if any. Used to bind
    /// deferred callbacks to their declaring scope.
    fn current_scope_object(&mut self) -> Option<ObjectId> {
        None
    }

    /// Push an object onto the evaluation scope stack (binding target, handler
    /// owner or QML function owner).
    fn push_scope(&mut self, object: ObjectId);

    /// Pop the innermost evaluation scope.
    fn pop_scope(&mut self);

    /// Look up a function declared on `object`.
    fn function_info(&mut self, object: ObjectId, name: &str) -> Option<FunctionInfo>;

    /// Look up an unqualified function in the current scope.
    fn lookup_function(&mut self, name: &str) -> Option<FunctionInfo>;

    /// Emit a signal declared on the current scope object (unqualified signal
    /// call such as `pinged(value)`). Returns true when such a signal existed.
    fn call_signal(&mut self, _name: &str, _args: &[QmlValue]) -> bool {
        false
    }

    /// Invoke a built-in method or declared signal on an object. Returns
    /// `None` when `name` is not a built-in method/signal so the interpreter
    /// can try a QML function with that name.
    fn call_method(
        &mut self,
        object: ObjectId,
        name: &str,
        args: &[QmlValue],
    ) -> Option<Result<QmlValue, JsError>>;

    /// Invoke a native global function installed on the engine. Returns
    /// `None` when no native function with that name exists.
    fn call_global_function(
        &mut self,
        _name: &str,
        _args: &[QmlValue],
    ) -> Option<Result<QmlValue, JsError>> {
        None
    }

    /// Update one entry of a Map stored as an identifier value (for example
    /// a script module constant such as `CACHE_STATS.paletteHits += 1`).
    fn update_map_property(
        &mut self,
        _identifier: &str,
        _key: &str,
        _value: QmlValue,
    ) -> Result<bool, JsError> {
        Ok(false)
    }

    /// Mutate a map stored in an object's property in place
    /// (`obj.map[key] = value`) without cloning the whole map or emitting a
    /// property-changed notification. Returns false when the property is not
    /// a plain map or the object/property is missing.
    fn update_object_map_property(
        &mut self,
        _object: ObjectId,
        _property: &str,
        _key: &str,
        _value: QmlValue,
    ) -> Result<bool, JsError> {
        Ok(false)
    }

    /// Read a single map entry from an object property without cloning the
    /// whole map (`obj.map[key]`). Returns `Ok(None)` when the property is not
    /// a plain map so callers can fall back to the generic member read.
    fn read_object_map_entry(
        &mut self,
        _object: ObjectId,
        _property: &str,
        _key: &str,
    ) -> Result<Option<QmlValue>, JsError> {
        Ok(None)
    }

    /// Invoke a method on the current evaluation scope object for an
    /// unqualified call such as `reload()` or `data()` in a handler.
    fn call_scope_method(
        &mut self,
        _name: &str,
        _args: &[QmlValue],
    ) -> Option<Result<QmlValue, JsError>> {
        None
    }

    /// Current engine clock in milliseconds (used by `Date.now()`).
    fn now_ms(&mut self) -> f64;

    /// Whether `name` is a callable built-in method or signal on `object`.
    /// Used by the QuickJS bridge to expose methods lazily.
    fn has_method(&mut self, _object: ObjectId, _name: &str) -> bool {
        false
    }

    /// Whether `name` names a signal declared in the current component scope.
    fn is_signal(&mut self, _name: &str) -> bool {
        false
    }

    /// Connect a script callback to a QML signal (`signal.connect(fn)`).
    fn connect_signal(
        &mut self,
        _object: ObjectId,
        _signal: &str,
        _callback: QmlValue,
    ) -> Result<(), JsError> {
        Err(JsError::new("signal connections are not supported"))
    }

    /// Disconnect a callback from a QML signal (`signal.disconnect(fn)`).
    fn disconnect_signal(
        &mut self,
        _object: ObjectId,
        _signal: &str,
        _callback: QmlValue,
    ) -> Result<(), JsError> {
        Ok(())
    }

    /// Emit a signal on an object from script (`obj.signal(args)`).
    fn emit_object_signal(
        &mut self,
        _object: ObjectId,
        _signal: &str,
        _args: &[QmlValue],
    ) -> Result<(), JsError> {
        Err(JsError::new("signal emission is not supported"))
    }

    /// Optional console sink. The headless default ignores output.
    fn log(&mut self, _message: &str) {}
}

/// Script evaluator interface.
pub trait JsEngine {
    /// Create a lightweight re-entrant engine sharing parsed-program caches,
    /// used to run nested QML signal handlers while another script is active.
    fn fork(&self) -> Option<Box<dyn JsEngine>> {
        None
    }

    /// Evaluate a binding body. Both expression bindings and block bindings
    /// with an explicit `return` are accepted.
    fn eval(&mut self, source: &str, host: &mut dyn JsHost) -> Result<QmlValue, JsError>;

    /// Execute a statement block (handler or function body) with optional
    /// positional parameters bound as locals.
    fn exec(
        &mut self,
        source: &str,
        host: &mut dyn JsHost,
        params: &[String],
        args: &[QmlValue],
    ) -> Result<JsFlow, JsError>;

    /// Invoke callbacks deferred during script evaluation (for example via
    /// `Qt.callLater`). Engines that do not support deferred calls return
    /// immediately.
    fn drain_deferred(&mut self, _host: &mut dyn JsHost) -> Result<(), JsError> {
        Ok(())
    }

    /// Invoke a callable value created by this engine (a QML function, a
    /// MiniJs closure or a signal handle) on behalf of the host.
    fn invoke_callable(
        &mut self,
        _host: &mut dyn JsHost,
        _callback: QmlValue,
        _args: Vec<QmlValue>,
    ) -> Result<QmlValue, JsError> {
        Err(JsError::new("callable invocation is not supported"))
    }
}
