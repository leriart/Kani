//! In-process `IpcHandler` registry and command dispatcher.
//!
//! Handlers register under a target name and expose functions (plus optional
//! readable properties). The registry validates target/function/arity and
//! invokes the handler closure without sockets or a Qt event loop, making it
//! directly callable from tests and future `Kani ipc` glue.

use std::collections::BTreeMap;
use std::sync::Arc;

/// IPC call error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IpcError {
    UnknownTarget(String),
    UnknownFunction { target: String, function: String },
    UnknownProperty { target: String, property: String },
    DuplicateTarget(String),
    Disabled(String),
    ArityMismatch { expected: usize, got: usize },
    Handler(String),
}

impl std::fmt::Display for IpcError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            IpcError::UnknownTarget(target) => write!(f, "unknown IPC target: {target}"),
            IpcError::UnknownFunction { target, function } => {
                write!(f, "unknown IPC function: {target}.{function}")
            }
            IpcError::UnknownProperty { target, property } => {
                write!(f, "unknown IPC property: {target}.{property}")
            }
            IpcError::DuplicateTarget(target) => write!(f, "IPC target already registered: {target}"),
            IpcError::Disabled(target) => write!(f, "IPC target disabled: {target}"),
            IpcError::ArityMismatch { expected, got } => {
                write!(f, "IPC arity mismatch: expected {expected}, got {got}")
            }
            IpcError::Handler(message) => write!(f, "IPC handler error: {message}"),
        }
    }
}

impl std::error::Error for IpcError {}

type FunctionClosure = Arc<dyn Fn(&[String]) -> Result<String, String> + Send + Sync>;
type PropertyClosure = Arc<dyn Fn() -> String + Send + Sync>;

/// One registered function.
#[derive(Clone)]
pub struct IpcFunction {
    pub name: String,
    pub arity: usize,
    pub return_type: String,
    pub parameter_names: Vec<String>,
    pub handler: FunctionClosure,
}

impl std::fmt::Debug for IpcFunction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IpcFunction")
            .field("name", &self.name)
            .field("arity", &self.arity)
            .field("return_type", &self.return_type)
            .field("parameter_names", &self.parameter_names)
            .finish_non_exhaustive()
    }
}

/// A QML-style `IpcHandler { target: "..." }` object model.
pub struct IpcHandler {
    target: String,
    enabled: bool,
    functions: BTreeMap<String, IpcFunction>,
    properties: BTreeMap<String, PropertyClosure>,
}

impl std::fmt::Debug for IpcHandler {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("IpcHandler")
            .field("target", &self.target)
            .field("enabled", &self.enabled)
            .field("functions", &self.functions.keys().collect::<Vec<_>>())
            .field("properties", &self.properties.keys().collect::<Vec<_>>())
            .finish()
    }
}

impl IpcHandler {
    pub fn new(target: impl Into<String>) -> Self {
        Self {
            target: target.into(),
            enabled: true,
            functions: BTreeMap::new(),
            properties: BTreeMap::new(),
        }
    }

    pub fn target(&self) -> &str {
        &self.target
    }

    pub fn set_target(&mut self, target: impl Into<String>) {
        self.target = target.into();
    }

    pub fn enabled(&self) -> bool {
        self.enabled
    }

    pub fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
    }

    pub fn with_function<F>(
        mut self,
        name: impl Into<String>,
        params: &[&str],
        return_type: impl Into<String>,
        handler: F,
    ) -> Self
    where
        F: Fn(&[String]) -> Result<String, String> + Send + Sync + 'static,
    {
        let name = name.into();
        self.functions.insert(
            name.clone(),
            IpcFunction {
                name,
                arity: params.len(),
                return_type: return_type.into(),
                parameter_names: params.iter().map(|p| p.to_string()).collect(),
                handler: Arc::new(handler),
            },
        );
        self
    }

    pub fn with_property<F>(mut self, name: impl Into<String>, getter: F) -> Self
    where
        F: Fn() -> String + Send + Sync + 'static,
    {
        self.properties.insert(name.into(), Arc::new(getter));
        self
    }

    /// Registers a property whose value is read from shared state.
    pub fn with_shared_property<F>(self, name: impl Into<String>, getter: F) -> Self
    where
        F: Fn() -> String + Send + Sync + 'static,
    {
        self.with_property(name, getter)
    }

    pub fn call(&self, function: &str, args: &[String]) -> Result<String, IpcError> {
        if !self.enabled {
            return Err(IpcError::Disabled(self.target.clone()));
        }
        let Some(entry) = self.functions.get(function) else {
            return Err(IpcError::UnknownFunction {
                target: self.target.clone(),
                function: function.to_string(),
            });
        };
        if args.len() != entry.arity {
            return Err(IpcError::ArityMismatch { expected: entry.arity, got: args.len() });
        }
        (entry.handler)(args).map_err(IpcError::Handler)
    }

    pub fn read_property(&self, property: &str) -> Result<String, IpcError> {
        if !self.enabled {
            return Err(IpcError::Disabled(self.target.clone()));
        }
        match self.properties.get(property) {
            Some(getter) => Ok(getter()),
            None => Err(IpcError::UnknownProperty {
                target: self.target.clone(),
                property: property.to_string(),
            }),
        }
    }

    /// Upstream-style description lines: `f <name> <ret> <arg> <type> ...`
    /// and `p <name> <type>`.
    pub fn describe(&self) -> Vec<String> {
        let mut lines = Vec::new();
        for function in self.functions.values() {
            let mut line = format!("f\u{1f}{}\u{1f}{}", function.name, function.return_type);
            for param in &function.parameter_names {
                line.push('\u{1f}');
                line.push_str(param);
                line.push('\u{1f}');
                line.push_str("s");
            }
            lines.push(line);
        }
        for property in self.properties.keys() {
            lines.push(format!("p\u{1f}{property}\u{1f}s"));
        }
        lines
    }
}

/// Registry of IPC handlers keyed by target.
#[derive(Default)]
pub struct IpcRegistry {
    handlers: BTreeMap<String, IpcHandler>,
}

impl IpcRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers a handler; fails if its target is already taken.
    pub fn register(&mut self, handler: IpcHandler) -> Result<(), IpcError> {
        let target = handler.target().to_string();
        if target.is_empty() {
            return Err(IpcError::UnknownTarget(target));
        }
        if self.handlers.contains_key(&target) {
            return Err(IpcError::DuplicateTarget(target));
        }
        self.handlers.insert(target, handler);
        Ok(())
    }

    pub fn unregister(&mut self, target: &str) -> Option<IpcHandler> {
        self.handlers.remove(target)
    }

    pub fn handler(&self, target: &str) -> Option<&IpcHandler> {
        self.handlers.get(target)
    }

    pub fn handler_mut(&mut self, target: &str) -> Option<&mut IpcHandler> {
        self.handlers.get_mut(target)
    }

    pub fn targets(&self) -> Vec<&str> {
        self.handlers.keys().map(String::as_str).collect()
    }

    pub fn call(&self, target: &str, function: &str, args: &[String]) -> Result<String, IpcError> {
        let Some(handler) = self.handlers.get(target) else {
            return Err(IpcError::UnknownTarget(target.to_string()));
        };
        handler.call(function, args)
    }

    pub fn read_property(&self, target: &str, property: &str) -> Result<String, IpcError> {
        let Some(handler) = self.handlers.get(target) else {
            return Err(IpcError::UnknownTarget(target.to_string()));
        };
        handler.read_property(property)
    }

    pub fn describe(&self, target: &str) -> Result<Vec<String>, IpcError> {
        let Some(handler) = self.handlers.get(target) else {
            return Err(IpcError::UnknownTarget(target.to_string()));
        };
        Ok(handler.describe())
    }
}

/// Parsed command-line style IPC request (`Kani ipc call target fn args...`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IpcRequest {
    List,
    Show { target: String },
    Call { target: String, function: String, args: Vec<String> },
    Property { target: String, property: String },
}

impl IpcRequest {
    /// Parses arguments after the `ipc` prefix.
    pub fn parse(args: &[String]) -> Result<Self, String> {
        match args {
            [cmd] if cmd == "list" => Ok(IpcRequest::List),
            [cmd, target] if cmd == "show" => Ok(IpcRequest::Show { target: target.clone() }),
            [cmd, target, function, rest @ ..] if cmd == "call" => Ok(IpcRequest::Call {
                target: target.clone(),
                function: function.clone(),
                args: rest.to_vec(),
            }),
            [cmd, target, property] if cmd == "property" => Ok(IpcRequest::Property {
                target: target.clone(),
                property: property.clone(),
            }),
            _ => Err(format!("invalid IPC command: {args:?}")),
        }
    }

    /// Dispatches the request against a registry, returning a textual reply.
    pub fn dispatch(&self, registry: &IpcRegistry) -> Result<String, IpcError> {
        match self {
            IpcRequest::List => Ok(registry.targets().join("\n")),
            IpcRequest::Show { target } => {
                let mut lines = registry.describe(target)?;
                if let Some(handler) = registry.handler(target) {
                    if !handler.enabled() {
                        return Err(IpcError::Disabled(target.clone()));
                    }
                }
                lines.insert(0, format!("target: {target}"));
                Ok(lines.join("\n"))
            }
            IpcRequest::Call { target, function, args } => registry.call(target, function, args),
            IpcRequest::Property { target, property } => registry.read_property(target, property),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn registry() -> IpcRegistry {
        let mut reg = IpcRegistry::new();
        reg.register(
            IpcHandler::new("shell")
                .with_function("ping", &[], "string", |_| Ok("pong".into()))
                .with_function("echo", &["text"], "string", |args| Ok(args[0].clone()))
                .with_function("fail", &[], "void", |_| Err("boom".into()))
                .with_property("version", || "0.1.29".into()),
        )
        .unwrap();
        reg
    }

    #[test]
    fn call_validates_target_function_and_arity() {
        let mut reg = registry();
        assert_eq!(reg.call("shell", "ping", &[]).unwrap(), "pong");
        assert_eq!(reg.call("shell", "echo", &["hi".into()]).unwrap(), "hi");
        assert_eq!(
            reg.call("shell", "echo", &[]),
            Err(IpcError::ArityMismatch { expected: 1, got: 0 })
        );
        assert!(matches!(reg.call("nope", "ping", &[]), Err(IpcError::UnknownTarget(_))));
        assert!(matches!(
            reg.call("shell", "missing", &[]),
            Err(IpcError::UnknownFunction { .. })
        ));
        assert_eq!(reg.call("shell", "fail", &[]), Err(IpcError::Handler("boom".into())));
        reg.handler_mut("shell").unwrap().set_enabled(false);
        assert_eq!(reg.call("shell", "ping", &[]), Err(IpcError::Disabled("shell".into())));
    }

    #[test]
    fn duplicate_targets_are_rejected_and_removal_works() {
        let mut reg = registry();
        assert_eq!(
            reg.register(IpcHandler::new("shell")),
            Err(IpcError::DuplicateTarget("shell".into()))
        );
        assert!(reg.register(IpcHandler::new("other")).is_ok());
        assert_eq!(reg.targets(), vec!["other", "shell"]);
        assert!(reg.unregister("other").is_some());
        assert!(reg.unregister("other").is_none());
    }

    #[test]
    fn properties_describe_and_parse_requests() {
        let reg = registry();
        assert_eq!(reg.read_property("shell", "version").unwrap(), "0.1.29");
        assert!(matches!(
            reg.read_property("shell", "nope"),
            Err(IpcError::UnknownProperty { .. })
        ));
        let lines = reg.describe("shell").unwrap();
        assert!(lines.iter().any(|l| l.starts_with("f\u{1f}ping\u{1f}string")));
        assert!(lines.iter().any(|l| l == "p\u{1f}version\u{1f}s"));

        let req = IpcRequest::parse(&["call".into(), "shell".into(), "echo".into(), "a".into()]).unwrap();
        assert_eq!(req.dispatch(&reg).unwrap(), "a");
        let show = IpcRequest::parse(&["show".into(), "shell".into()]).unwrap();
        assert!(show.dispatch(&reg).unwrap().contains("target: shell"));
        let list = IpcRequest::parse(&["list".into()]).unwrap();
        assert_eq!(list.dispatch(&reg).unwrap(), "shell");
        assert!(IpcRequest::parse(&["bogus".into()]).is_err());
    }
}
