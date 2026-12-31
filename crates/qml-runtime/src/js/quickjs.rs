//! QuickJS-backed script evaluator implemented with `rquickjs`.
//!
//! The engine is only compiled when the optional `quickjs` feature is enabled.
//! It implements the same [`JsEngine`]/[`JsHost`] boundary as [`MiniJs`], so
//! the object model and reactive binding graph are unchanged. Property reads,
//! writes, identifiers, functions and signals always go through [`JsHost`],
//! which keeps dependency tracking and binding semantics intact.
//!
//! QML scopes are exposed to JavaScript through a `with` proxy: property and
//! identifier access is resolved lazily by the host instead of snapshotting
//! QML values into JS objects.

use std::cell::Cell;
use std::collections::BTreeMap;

use rquickjs::{
    Array, Ctx, Exception, Function, Object, Value,
};

use crate::object::ObjectId;
use crate::value::{FunctionRef, QmlValue};

use super::{JsEngine, JsError, JsFlow, JsHost};

thread_local! {
    /// Raw pointer to the host active during the current evaluation. It is
    /// only valid while the guard created in `eval`/`exec` is alive; QuickJS
    /// callbacks are synchronous and never outlive that scope.
    static ACTIVE_HOST: Cell<Option<*mut (dyn JsHost + 'static)>> = const { Cell::new(None) };
}

struct HostGuard {
    previous: Option<*mut (dyn JsHost + 'static)>,
}

impl HostGuard {
    fn enter(host: &mut dyn JsHost) -> Self {
        // Safety: the pointer is erased only for storage in a thread-local.
        // It is restored before `host` goes out of scope and QuickJS host
        // callbacks are synchronous.
        let pointer: *mut (dyn JsHost + 'static) =
            unsafe { std::mem::transmute(host as *mut dyn JsHost) };
        ACTIVE_HOST.with(|cell| {
            let previous = cell.replace(Some(pointer));
            Self { previous }
        })
    }
}

impl Drop for HostGuard {
    fn drop(&mut self) {
        ACTIVE_HOST.with(|cell| {
            cell.set(self.previous);
        });
    }
}

fn host_ptr() -> Option<*mut (dyn JsHost + 'static)> {
    ACTIVE_HOST.with(|cell| cell.get())
}

/// QuickJS-backed evaluator with a persistent runtime and context.
pub struct QuickJs {
    runtime: rquickjs::Runtime,
    context: rquickjs::Context,
}

impl Default for QuickJs {
    fn default() -> Self {
        Self::new()
    }
}

impl QuickJs {
    pub fn new() -> Self {
        let runtime = rquickjs::Runtime::new().expect("failed to create QuickJS runtime");
        let context = rquickjs::Context::full(&runtime).expect("failed to create QuickJS context");
        let engine = Self { runtime, context };
        engine.install_bridge();
        engine
    }

    fn install_bridge(&self) {
        self.context.with(|ctx| {
            install_builtins(&ctx).expect("failed to install QuickJS bridge");
        });
    }

    fn run(
        &mut self,
        source: &str,
        host: &mut dyn JsHost,
        params: &[String],
        args: &[QmlValue],
        expression: bool,
    ) -> Result<QmlValue, JsError> {
        let _guard = HostGuard::enter(host);
        let result = self.context.with(|ctx| {
            let eval: Function = ctx
                .globals()
                .get("__qml_eval")
                .map_err(|error| JsError::new(error.to_string()))?;
            let js_args = Array::new(ctx.clone()).map_err(|e| JsError::new(e.to_string()))?;
            for (index, arg) in args.iter().enumerate() {
                let value = qml_to_js(&ctx, arg).map_err(|e| JsError::new(e.to_string()))?;
                js_args
                    .set(index, value)
                    .map_err(|e| JsError::new(e.to_string()))?;
            }
            let js_params: Vec<String> = params.to_vec();
            let value: Value = eval
                .call((
                    source.to_string(),
                    expression,
                    js_params,
                    js_args,
                ))
                .map_err(|_| take_exception(&ctx))?;
            Ok(js_to_qml(&ctx, &value))
        });
        // Keep the runtime fields live; the context borrow is only active
        // inside `with`.
        let _ = &self.runtime;
        result
    }
}

impl JsEngine for QuickJs {
    fn eval(&mut self, source: &str, host: &mut dyn JsHost) -> Result<QmlValue, JsError> {
        let trimmed = source.trim();
        let expression = !trimmed.starts_with('{');
        self.run(source, host, &[], &[], expression)
    }

    fn exec(
        &mut self,
        source: &str,
        host: &mut dyn JsHost,
        params: &[String],
        args: &[QmlValue],
    ) -> Result<JsFlow, JsError> {
        let value = self.run(source, host, params, args, false)?;
        Ok(JsFlow::Normal(value))
    }
}

fn take_exception(ctx: &Ctx<'_>) -> JsError {
    let exception = ctx.catch();
    if let Some(text) = exception.as_string().and_then(|text| text.to_string().ok()) {
        return JsError::new(text);
    }
    if let Some(object) = exception.as_object() {
        let message: Option<String> = object.get("message").ok();
        let stack: Option<String> = object.get("stack").ok();
        if let Some(message) = &message {
            if let Some(stack) = stack.filter(|stack| !stack.is_empty()) {
                if stack.contains(message) {
                    return JsError::new(stack);
                }
            }
            return JsError::new(message.clone());
        }
    }
    JsError::new("JavaScript exception")
}

fn js_error(ctx: &Ctx<'_>, message: impl AsRef<str>) -> rquickjs::Error {
    Exception::throw_message(ctx, message.as_ref())
}

fn install_builtins<'js>(ctx: &Ctx<'js>) -> rquickjs::Result<()> {
    let globals = ctx.globals();

    globals.set(
        "__qml_read_member",
        Function::new(
            ctx.clone(),
            |ctx: Ctx<'js>, id: f64, name: String| -> rquickjs::Result<Value<'js>> {
                let object = ObjectId(id.max(0.0) as u64);
                let pointer = host_ptr().ok_or_else(|| js_error(&ctx, "no active QML host"))?;
                let host = unsafe { &mut *pointer };
                if let Some(value) = host.read_property(object, &name) {
                    return qml_to_js(&ctx, &value);
                }
                if let Some(info) = host.function_info(object, &name) {
                    return make_qml_function(&ctx, &info);
                }
                if host.has_method(object, &name) {
                    let helper: Function = ctx.globals().get("__qml_make_method")?;
                    return helper.call((id, name));
                }
                Ok(Value::new_undefined(ctx.clone()))
            },
        )?,
    )?;

    globals.set(
        "__qml_write",
        Function::new(
            ctx.clone(),
            |ctx: Ctx<'js>, id: f64, name: String, value: Value<'js>| -> rquickjs::Result<()> {
                let object = ObjectId(id.max(0.0) as u64);
                let converted = js_to_qml(&ctx, &value);
                let pointer = host_ptr().ok_or_else(|| js_error(&ctx, "no active QML host"))?;
                let host = unsafe { &mut *pointer };
                host.write_property(object, &name, converted)
                    .map_err(|error| js_error(&ctx, error.message))?;
                Ok(())
            },
        )?,
    )?;

    globals.set(
        "__qml_has_member",
        Function::new(
            ctx.clone(),
            |ctx: Ctx<'js>, id: f64, name: String| -> rquickjs::Result<bool> {
                let object = ObjectId(id.max(0.0) as u64);
                let pointer = host_ptr().ok_or_else(|| js_error(&ctx, "no active QML host"))?;
                let host = unsafe { &mut *pointer };
                Ok(host.read_property(object, &name).is_some()
                    || host.function_info(object, &name).is_some()
                    || host.has_method(object, &name))
            },
        )?,
    )?;

    globals.set(
        "__qml_has_binding",
        Function::new(
            ctx.clone(),
            |ctx: Ctx<'js>, name: String| -> rquickjs::Result<bool> {
                let pointer = host_ptr().ok_or_else(|| js_error(&ctx, "no active QML host"))?;
                let host = unsafe { &mut *pointer };
                Ok(host.lookup_identifier(&name).is_some()
                    || host.lookup_function(&name).is_some()
                    || host.is_signal(&name))
            },
        )?,
    )?;

    globals.set(
        "__qml_lookup_binding",
        Function::new(
            ctx.clone(),
            |ctx: Ctx<'js>, name: String| -> rquickjs::Result<Value<'js>> {
                let pointer = host_ptr().ok_or_else(|| js_error(&ctx, "no active QML host"))?;
                let host = unsafe { &mut *pointer };
                if let Some(value) = host.lookup_identifier(&name) {
                    return qml_to_js(&ctx, &value);
                }
                if let Some(info) = host.lookup_function(&name) {
                    return make_qml_function(&ctx, &info);
                }
                if host.is_signal(&name) {
                    let helper: Function = ctx.globals().get("__qml_make_signal")?;
                    return helper.call((name,));
                }
                Ok(Value::new_undefined(ctx.clone()))
            },
        )?,
    )?;

    globals.set(
        "__qml_write_binding",
        Function::new(
            ctx.clone(),
            |ctx: Ctx<'js>, name: String, value: Value<'js>| -> rquickjs::Result<()> {
                let converted = js_to_qml(&ctx, &value);
                let pointer = host_ptr().ok_or_else(|| js_error(&ctx, "no active QML host"))?;
                let host = unsafe { &mut *pointer };
                host.write_identifier(&name, converted)
                    .map_err(|error| js_error(&ctx, error.message))?;
                Ok(())
            },
        )?,
    )?;

    globals.set(
        "__qml_push_scope",
        Function::new(
            ctx.clone(),
            |ctx: Ctx<'js>, owner: f64| -> rquickjs::Result<()> {
                let pointer = host_ptr().ok_or_else(|| js_error(&ctx, "no active QML host"))?;
                let host = unsafe { &mut *pointer };
                host.push_scope(ObjectId(owner.max(0.0) as u64));
                Ok(())
            },
        )?,
    )?;

    globals.set(
        "__qml_pop_scope",
        Function::new(ctx.clone(), |ctx: Ctx<'js>| -> rquickjs::Result<()> {
            let pointer = host_ptr().ok_or_else(|| js_error(&ctx, "no active QML host"))?;
            let host = unsafe { &mut *pointer };
            host.pop_scope();
            Ok(())
        })?,
    )?;

    globals.set(
        "__qml_this_id",
        Function::new(ctx.clone(), |ctx: Ctx<'js>| -> rquickjs::Result<f64> {
            let pointer = host_ptr().ok_or_else(|| js_error(&ctx, "no active QML host"))?;
            let host = unsafe { &mut *pointer };
            Ok(match host.lookup_identifier("this") {
                Some(QmlValue::Object(id)) => id.0 as f64,
                _ => -1.0,
            })
        })?,
    )?;

    globals.set(
        "__qml_call_method",
        Function::new(
            ctx.clone(),
            |ctx: Ctx<'js>,
             owner: f64,
             name: String,
             args: Value<'js>|
             -> rquickjs::Result<Value<'js>> {
                let object = ObjectId(owner.max(0.0) as u64);
                let converted = match args.as_array() {
                    Some(array) => {
                        let mut values = Vec::with_capacity(array.len());
                        for index in 0..array.len() {
                            let value: Value = array.get(index)?;
                            values.push(js_to_qml(&ctx, &value));
                        }
                        values
                    }
                    None => Vec::new(),
                };
                let pointer = host_ptr().ok_or_else(|| js_error(&ctx, "no active QML host"))?;
                let host = unsafe { &mut *pointer };
                match host.call_method(object, &name, &converted) {
                    Some(Ok(value)) => qml_to_js(&ctx, &value),
                    Some(Err(error)) => Err(js_error(&ctx, error.message)),
                    None => Ok(Value::new_undefined(ctx.clone())),
                }
            },
        )?,
    )?;

    globals.set(
        "__qml_call_signal",
        Function::new(
            ctx.clone(),
            |ctx: Ctx<'js>, name: String, args: Value<'js>| -> rquickjs::Result<()> {
                let converted = match args.as_array() {
                    Some(array) => {
                        let mut values = Vec::with_capacity(array.len());
                        for index in 0..array.len() {
                            let value: Value = array.get(index)?;
                            values.push(js_to_qml(&ctx, &value));
                        }
                        values
                    }
                    None => Vec::new(),
                };
                let pointer = host_ptr().ok_or_else(|| js_error(&ctx, "no active QML host"))?;
                let host = unsafe { &mut *pointer };
                host.call_signal(&name, &converted);
                Ok(())
            },
        )?,
    )?;

    let bootstrap = r#"
        globalThis.__qml_make_object = function(id) {
            var target = {};
            return new Proxy(target, {
                get: function(t, prop) {
                    if (prop === "__qml_object_id__") return id;
                    if (typeof prop === "string") return __qml_read_member(id, prop);
                    return undefined;
                },
                set: function(t, prop, value) {
                    if (typeof prop === "string" && prop !== "__qml_object_id__") {
                        __qml_write(id, prop, value);
                    }
                    return true;
                },
                has: function(t, prop) {
                    if (prop === "__qml_object_id__") return true;
                    if (typeof prop === "string") return __qml_has_member(id, prop);
                    return false;
                }
            });
        };
        globalThis.__qml_make_qml_fn = function(owner, params, body) {
            var fn = Function.apply(null, params.concat(["with(__qml_scope__){ " + body + " }"]));
            return function() {
                __qml_push_scope(owner);
                try {
                    return fn.apply(__qml_make_object(owner), arguments);
                } finally {
                    __qml_pop_scope();
                }
            };
        };
        globalThis.__qml_make_method = function(owner, name) {
            return function() {
                return __qml_call_method(owner, name, Array.prototype.slice.call(arguments));
            };
        };
        globalThis.__qml_make_signal = function(name) {
            return function() {
                __qml_call_signal(name, Array.prototype.slice.call(arguments));
                return undefined;
            };
        };
        globalThis.__qml_scope__ = new Proxy({}, {
            has: function(t, prop) {
                if (typeof prop !== "string") return false;
                return __qml_has_binding(prop);
            },
            get: function(t, prop) {
                if (typeof prop !== "string") return undefined;
                return __qml_lookup_binding(prop);
            },
            set: function(t, prop, value) {
                if (typeof prop !== "string") return false;
                __qml_write_binding(prop, value);
                return true;
            }
        });
        globalThis.__qml_eval = function(source, isExpr, params, args) {
            var id = __qml_this_id();
            var self = id >= 0 ? __qml_make_object(id) : undefined;
            var body = isExpr
                ? ("with(__qml_scope__){ return (" + source + "); }")
                : ("with(__qml_scope__){ " + source + " }");
            var fn = Function.apply(null, params.concat([body]));
            return fn.apply(self, args);
        };
    "#;
    ctx.eval::<(), _>(bootstrap)?;
    Ok(())
}

fn make_qml_function<'js>(
    ctx: &Ctx<'js>,
    info: &super::FunctionInfo,
) -> rquickjs::Result<Value<'js>> {
    let helper: Function = ctx.globals().get("__qml_make_qml_fn")?;
    helper.call((
        info.owner.0 as f64,
        info.params.clone(),
        info.body.to_string(),
    ))
}

fn qml_object<'js>(ctx: &Ctx<'js>, id: ObjectId) -> rquickjs::Result<Value<'js>> {
    let helper: Function = ctx.globals().get("__qml_make_object")?;
    helper.call((id.0 as f64,))
}

fn qml_to_js<'js>(ctx: &Ctx<'js>, value: &QmlValue) -> rquickjs::Result<Value<'js>> {
    Ok(match value {
        QmlValue::Undefined => Value::new_undefined(ctx.clone()),
        QmlValue::Null => Value::new_null(ctx.clone()),
        QmlValue::Bool(inner) => Value::new_bool(ctx.clone(), *inner),
        QmlValue::Number(number) => Value::new_number(ctx.clone(), *number),
        QmlValue::String(text) => rquickjs::String::from_str(ctx.clone(), text)?.into_value(),
        QmlValue::Array(values) => {
            let array = Array::new(ctx.clone())?;
            for (index, item) in values.iter().enumerate() {
                array.set(index, qml_to_js(ctx, item)?)?;
            }
            array.into_value()
        }
        QmlValue::Map(map) => {
            let object = Object::new(ctx.clone())?;
            for (key, item) in map {
                object.set(key.clone(), qml_to_js(ctx, item)?)?;
            }
            object.into_value()
        }
        QmlValue::Object(id) => qml_object(ctx, *id)?,
        QmlValue::Function(FunctionRef::Qml { owner, name }) => {
            let pointer = host_ptr();
            let info = pointer.and_then(|pointer| {
                let host = unsafe { &mut *pointer };
                host.function_info(*owner, name)
            });
            match info {
                Some(info) => make_qml_function(ctx, &info)?,
                None => Value::new_undefined(ctx.clone()),
            }
        }
        QmlValue::Function(
            FunctionRef::Builtin(_) | FunctionRef::Local(_) | FunctionRef::Signal { .. },
        ) => Value::new_undefined(ctx.clone()),
    })
}

fn js_to_qml<'js>(ctx: &Ctx<'js>, value: &Value<'js>) -> QmlValue {
    if value.is_undefined() {
        return QmlValue::Undefined;
    }
    if value.is_null() {
        return QmlValue::Null;
    }
    if let Some(inner) = value.as_bool() {
        return QmlValue::Bool(inner);
    }
    if let Some(number) = value.as_number() {
        return QmlValue::Number(number);
    }
    if let Some(number) = value.as_float() {
        return QmlValue::Number(number);
    }
    if let Some(number) = value.as_int() {
        return QmlValue::Number(number as f64);
    }
    if let Some(text) = value.as_string().and_then(|text| text.to_string().ok()) {
        return QmlValue::String(text);
    }
    if let Some(array) = value.as_array() {
        let mut values = Vec::with_capacity(array.len());
        for index in 0..array.len() {
            match array.get::<Value>(index) {
                Ok(item) => values.push(js_to_qml(ctx, &item)),
                Err(_) => values.push(QmlValue::Undefined),
            }
        }
        return QmlValue::Array(values);
    }
    if let Some(object) = value.as_object() {
        if let Ok(id_value) = object.get::<_, Value>("__qml_object_id__") {
            if let Some(id) = id_value.as_number() {
                if id >= 0.0 {
                    return QmlValue::Object(ObjectId(id as u64));
                }
            }
        }
        let mut map = BTreeMap::new();
        for key in object.keys::<String>() {
            let Ok(key) = key else { continue };
            let Ok(item) = object.get::<_, Value>(key.as_str()) else {
                continue;
            };
            map.insert(key, js_to_qml(ctx, &item));
        }
        return QmlValue::Map(map);
    }
    if value.is_function() {
        // Plain JS function closures cannot be stored in `QmlValue`; they are
        // represented as an opaque undefined value.
        return QmlValue::Undefined;
    }
    QmlValue::Undefined
}
