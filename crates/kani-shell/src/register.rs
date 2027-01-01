//! QML type metadata registration for [`qml_runtime::TypeRegistry`].
//!
//! Every model in this crate has a thin metadata entry so QML documents can
//! declare and bind its properties. Runtime behavior (spawning processes,
//! watching files, serving notifications) lives in the Rust models; the QML
//! binding layer can drive them through the `objectName`/property convention.

use qml_runtime::{Engine, QmlValue, TypeMetadata, TypeRegistry};
use qml_syntax::PropertyKind;

/// Registers every `kani-shell` type into the given registry.
pub fn register_types(registry: &mut TypeRegistry) {
    register_window_types(registry);
    register_io_types(registry);
    register_service_types(registry);
}

/// Convenience helper registering the types into an [`Engine`].
pub fn register_engine_types(engine: &mut Engine) {
    let mut registry = engine.types().clone();
    register_types(&mut registry);
    for name in registry.names().map(str::to_string).collect::<Vec<_>>() {
        if let Some(metadata) = registry.get(&name) {
            engine.register_type(metadata.clone());
        }
    }
}

fn register_window_types(registry: &mut TypeRegistry) {
    registry.register(
        TypeMetadata::new("PanelWindow")
            .with_property("screen", PropertyKind::String, QmlValue::String(String::new()))
            .with_property("anchors", PropertyKind::Var, QmlValue::Undefined)
            .with_property("margins", PropertyKind::Var, QmlValue::Undefined)
            .with_property("exclusiveZone", PropertyKind::Int, QmlValue::Number(-1.0))
            .with_property("exclusionMode", PropertyKind::Int, QmlValue::Number(0.0))
            .with_property("layer", PropertyKind::Int, QmlValue::Number(2.0))
            .with_property("namespace", PropertyKind::String, QmlValue::String(String::from("panel")))
            .with_property("color", PropertyKind::Color, QmlValue::String(String::from("transparent")))
            .with_property("focusable", PropertyKind::Bool, QmlValue::Bool(false))
            .with_property("visible", PropertyKind::Bool, QmlValue::Bool(true))
            .with_property("implicitWidth", PropertyKind::Real, QmlValue::Number(0.0))
            .with_property("implicitHeight", PropertyKind::Real, QmlValue::Number(0.0))
            .with_signal("visibleChanged", &[])
            .with_signal("implicitWidthChanged", &[])
            .with_signal("implicitHeightChanged", &[]),
    );

    registry.register(
        TypeMetadata::new("FloatingWindow")
            .with_property("title", PropertyKind::String, QmlValue::String(String::new()))
            .with_property("x", PropertyKind::Real, QmlValue::Number(0.0))
            .with_property("y", PropertyKind::Real, QmlValue::Number(0.0))
            .with_property("width", PropertyKind::Real, QmlValue::Number(0.0))
            .with_property("height", PropertyKind::Real, QmlValue::Number(0.0))
            .with_property("visible", PropertyKind::Bool, QmlValue::Bool(false))
            .with_property("color", PropertyKind::Color, QmlValue::String(String::from("transparent")))
            .with_property("focusable", PropertyKind::Bool, QmlValue::Bool(true))
            .with_signal("visibleChanged", &[])
            .with_method("show", &[], "Show the floating window")
            .with_method("hide", &[], "Hide the floating window"),
    );

    registry.register(
        TypeMetadata::new("PopupWindow")
            .with_property("anchorRect", PropertyKind::Var, QmlValue::Undefined)
            .with_property("anchorGravity", PropertyKind::Int, QmlValue::Number(0.0))
            .with_property("popupGravity", PropertyKind::Int, QmlValue::Number(0.0))
            .with_property("offset", PropertyKind::Var, QmlValue::Undefined)
            .with_property("color", PropertyKind::Color, QmlValue::String(String::from("transparent")))
            .with_property("visible", PropertyKind::Bool, QmlValue::Bool(false))
            .with_property("open", PropertyKind::Bool, QmlValue::Bool(false))
            .with_signal("closed", &[])
            .with_method("close", &[], "Close the popup"),
    );

    registry.register(
        TypeMetadata::new("Variants")
            .with_property("model", PropertyKind::List, QmlValue::Array(Vec::new()))
            .with_property("delegate", PropertyKind::Var, QmlValue::Undefined)
            .with_property("currentIndex", PropertyKind::Int, QmlValue::Number(-1.0))
            .with_property("availableWidth", PropertyKind::Real, QmlValue::Number(0.0))
            .with_signal("currentIndexChanged", &[]),
    );

    registry.register(
        TypeMetadata::new("ShellRoot")
            .with_property("name", PropertyKind::String, QmlValue::String(String::new()))
            .with_property("source", PropertyKind::String, QmlValue::String(String::new())),
    );

    registry.register(
        TypeMetadata::new("ShellModel")
            .with_property("active", PropertyKind::String, QmlValue::String(String::new()))
            .with_method("setActive", &["name"], "Select the active shell root"),
    );
}

fn register_io_types(registry: &mut TypeRegistry) {
    registry.register(
        TypeMetadata::new("FileView")
            .with_property("path", PropertyKind::String, QmlValue::String(String::new()))
            .with_readonly_property("text", PropertyKind::String, QmlValue::String(String::new()))
            .with_readonly_property("data", PropertyKind::String, QmlValue::String(String::new()))
            .with_property("preload", PropertyKind::Bool, QmlValue::Bool(false))
            .with_property("watchChanges", PropertyKind::Bool, QmlValue::Bool(false))
            .with_property("blockWrites", PropertyKind::Bool, QmlValue::Bool(false))
            .with_property("atomicWrites", PropertyKind::Bool, QmlValue::Bool(false))
            .with_property("blockLoading", PropertyKind::Bool, QmlValue::Bool(false))
            .with_property("blockAllReads", PropertyKind::Bool, QmlValue::Bool(false))
            .with_property("printErrors", PropertyKind::Bool, QmlValue::Bool(false))
            .with_property("adapter", PropertyKind::Var, QmlValue::Undefined)
            .with_readonly_property("loaded", PropertyKind::Bool, QmlValue::Bool(false))
            .with_method("reload", &[], "Reload the file from disk")
            .with_method("setText", &["text"], "Write text through the adapter")
            .with_method("setData", &["data"], "Write raw data")
            .with_method("writeAdapter", &[], "Write adapter output")
            .with_method("waitForJob", &[], "Wait for pending IO")
            .with_signal("loaded", &[])
            .with_signal("loadFailed", &["error"])
            .with_signal("saved", &[])
            .with_signal("saveFailed", &["error"])
            .with_signal("fileChanged", &[])
            .with_signal("adapterUpdated", &[])
            .with_signal("textChanged", &[])
            .with_signal("dataChanged", &[]),
    );

    registry.register(
        TypeMetadata::new("FileViewError")
            .with_method("toString", &["value"], "Human-readable error name"),
    );

    registry.register(
        TypeMetadata::new("Process")
            .with_property("running", PropertyKind::Bool, QmlValue::Bool(false))
            .with_property("command", PropertyKind::List, QmlValue::Array(Vec::new()))
            .with_property("workingDirectory", PropertyKind::String, QmlValue::String(String::new()))
            .with_property("environment", PropertyKind::Var, QmlValue::Undefined)
            .with_property("clearEnvironment", PropertyKind::Bool, QmlValue::Bool(false))
            .with_property("stdinEnabled", PropertyKind::Bool, QmlValue::Bool(false))
            .with_property("stdout", PropertyKind::Var, QmlValue::Undefined)
            .with_property("stderr", PropertyKind::Var, QmlValue::Undefined)
            .with_readonly_property("processId", PropertyKind::Var, QmlValue::Undefined)
            .with_method("exec", &["context"], "Run with an execution context")
            .with_method("write", &["data"], "Write to stdin")
            .with_method("signal", &["signal"], "Signal the child")
            .with_method("startDetached", &[], "Start detached")
            .with_signal("started", &[])
            .with_signal("exited", &["exitCode", "exitStatus"]),
    );

    registry.register(
        TypeMetadata::new("RawLevelsParser")
            .with_readonly_property("levels", PropertyKind::List, QmlValue::Array(Vec::new()))
            .with_readonly_property("peak", PropertyKind::Real, QmlValue::Number(0.0))
            .with_readonly_property("frameCount", PropertyKind::Int, QmlValue::Number(0.0))
            .with_method("feed", &["data"], "Feed raw 16-bit frame bytes")
            .with_method("reset", &[], "Drop buffered bytes and reference peak")
            .with_signal("levelsChanged", &[])
            .with_signal("frameReceived", &["frame", "peak", "index"]),
    );

    registry.register(
        TypeMetadata::new("RawLevelSource")
            .with_property("running", PropertyKind::Bool, QmlValue::Bool(false))
            .with_property("command", PropertyKind::String, QmlValue::String(String::from("cava")))
            .with_property("bands", PropertyKind::Int, QmlValue::Number(128.0))
            .with_property("framerate", PropertyKind::Int, QmlValue::Number(30.0))
            .with_readonly_property("levels", PropertyKind::List, QmlValue::Array(Vec::new()))
            .with_readonly_property("peak", PropertyKind::Real, QmlValue::Number(0.0))
            .with_readonly_property("frameCount", PropertyKind::Int, QmlValue::Number(0.0))
            .with_readonly_property("errorString", PropertyKind::String, QmlValue::String(String::new()))
            .with_method("restart", &[], "Restart the level source")
            .with_signal("levelsChanged", &[])
            .with_signal("errorChanged", &[])
            .with_signal("exited", &["exitCode", "crashed"]),
    );

    registry.register(
        TypeMetadata::new("IpcHandler")
            .with_property("enabled", PropertyKind::Bool, QmlValue::Bool(true))
            .with_property("target", PropertyKind::String, QmlValue::String(String::new()))
            .with_method("describe", &[], "Describe registered functions and properties"),
    );
}

fn register_service_types(registry: &mut TypeRegistry) {
    registry.register(
        TypeMetadata::new("Mpris")
            .with_property("players", PropertyKind::List, QmlValue::Array(Vec::new()))
            .with_property("player", PropertyKind::Var, QmlValue::Undefined),
    );

    registry.register(
        TypeMetadata::new("MprisPlayer")
            .with_property("identity", PropertyKind::String, QmlValue::String(String::new()))
            .with_property("playbackStatus", PropertyKind::Int, QmlValue::Number(0.0))
            .with_property("isPlaying", PropertyKind::Bool, QmlValue::Bool(false))
            .with_property("trackTitle", PropertyKind::String, QmlValue::String(String::new()))
            .with_property("trackArtist", PropertyKind::String, QmlValue::String(String::new()))
            .with_property("trackAlbum", PropertyKind::String, QmlValue::String(String::new()))
            .with_property("trackLength", PropertyKind::Int, QmlValue::Number(0.0))
            .with_property("position", PropertyKind::Int, QmlValue::Number(0.0))
            .with_property("volume", PropertyKind::Real, QmlValue::Number(1.0))
            .with_property("loopMode", PropertyKind::Int, QmlValue::Number(0.0))
            .with_property("shuffle", PropertyKind::Bool, QmlValue::Bool(false))
            .with_property("canPlay", PropertyKind::Bool, QmlValue::Bool(false))
            .with_property("canPause", PropertyKind::Bool, QmlValue::Bool(false))
            .with_property("canGoNext", PropertyKind::Bool, QmlValue::Bool(false))
            .with_property("canGoPrevious", PropertyKind::Bool, QmlValue::Bool(false))
            .with_property("canSeek", PropertyKind::Bool, QmlValue::Bool(false))
            .with_method("play", &[], "Play")
            .with_method("pause", &[], "Pause")
            .with_method("playPause", &[], "Toggle play/pause")
            .with_method("next", &[], "Next track")
            .with_method("previous", &[], "Previous track")
            .with_method("seek", &["offset"], "Seek relative in microseconds")
            .with_method("setPosition", &["trackId", "position"], "Seek absolute")
            .with_signal("propertiesChanged", &[])
            .with_signal("seeked", &["position"])
            .with_signal("playerRemoved", &[]),
    );

    registry.register(
        TypeMetadata::new("NotificationServer")
            .with_property("keepOnReload", PropertyKind::Bool, QmlValue::Bool(true))
            .with_readonly_property("capabilities", PropertyKind::List, QmlValue::Array(Vec::new()))
            .with_readonly_property("notifications", PropertyKind::List, QmlValue::Array(Vec::new()))
            .with_method("start", &["capabilities", "keep"], "Attach and start serving")
            .with_method("closeNotification", &["id"], "Close a live notification")
            .with_signal("notified", &["id", "notification"])
            .with_signal("closed", &["id", "reason"])
            .with_signal("actionInvoked", &["id", "action"]),
    );

    registry.register(
        TypeMetadata::new("UPower")
            .with_property("onBattery", PropertyKind::Bool, QmlValue::Bool(false))
            .with_property("lidIsClosed", PropertyKind::Bool, QmlValue::Bool(false))
            .with_property("displayDevice", PropertyKind::Var, QmlValue::Undefined)
            .with_readonly_property("percentage", PropertyKind::Real, QmlValue::Number(0.0))
            .with_readonly_property("charging", PropertyKind::Bool, QmlValue::Bool(false))
            .with_property("devices", PropertyKind::List, QmlValue::Array(Vec::new()))
            .with_signal("propertiesChanged", &[]),
    );

    registry.register(
        TypeMetadata::new("Pipewire")
            .with_readonly_property("nodes", PropertyKind::List, QmlValue::Array(Vec::new()))
            .with_readonly_property("defaultSink", PropertyKind::Var, QmlValue::Undefined)
            .with_readonly_property("defaultSource", PropertyKind::Var, QmlValue::Undefined)
            .with_property("maxVolume", PropertyKind::Real, QmlValue::Number(1.5))
            .with_method("setVolume", &["nodeId", "volume"], "Set node volume")
            .with_method("setMuted", &["nodeId", "muted"], "Mute/unmute node")
            .with_signal("nodesChanged", &[]),
    );

    registry.register(
        TypeMetadata::new("SystemTrayItem")
            .with_property("id", PropertyKind::String, QmlValue::String(String::new()))
            .with_property("title", PropertyKind::String, QmlValue::String(String::new()))
            .with_property("status", PropertyKind::Int, QmlValue::Number(1.0))
            .with_property("category", PropertyKind::Int, QmlValue::Number(0.0))
            .with_property("icon", PropertyKind::String, QmlValue::String(String::new()))
            .with_property("attentionIcon", PropertyKind::String, QmlValue::String(String::new()))
            .with_property("menuPath", PropertyKind::String, QmlValue::String(String::new()))
            .with_property("itemIsMenu", PropertyKind::Bool, QmlValue::Bool(false))
            .with_method("activate", &[], "Primary activation")
            .with_method("secondaryActivate", &[], "Secondary activation"),
    );

    registry.register(
        TypeMetadata::new("DBusMenu")
            .with_property("root", PropertyKind::Var, QmlValue::Undefined)
            .with_readonly_property("revision", PropertyKind::Int, QmlValue::Number(1.0))
            .with_method("click", &["id"], "Activate a menu item")
            .with_signal("provided", &[]),
    );

    registry.register(
        TypeMetadata::new("Bluetooth")
            .with_readonly_property("adapters", PropertyKind::List, QmlValue::Array(Vec::new()))
            .with_readonly_property("devices", PropertyKind::List, QmlValue::Array(Vec::new()))
            .with_signal("deviceChanged", &[]),
    );

    registry.register(
        TypeMetadata::new("BluetoothDevice")
            .with_property("address", PropertyKind::String, QmlValue::String(String::new()))
            .with_property("name", PropertyKind::String, QmlValue::String(String::new()))
            .with_property("alias", PropertyKind::String, QmlValue::String(String::new()))
            .with_property("paired", PropertyKind::Bool, QmlValue::Bool(false))
            .with_property("trusted", PropertyKind::Bool, QmlValue::Bool(false))
            .with_property("connected", PropertyKind::Bool, QmlValue::Bool(false))
            .with_property("battery", PropertyKind::Real, QmlValue::Number(-1.0))
            .with_method("connect", &[], "Connect the device")
            .with_method("disconnect", &[], "Disconnect the device"),
    );

    registry.register(
        TypeMetadata::new("NetworkConnection")
            .with_property("id", PropertyKind::String, QmlValue::String(String::new()))
            .with_property("uuid", PropertyKind::String, QmlValue::String(String::new()))
            .with_property("type", PropertyKind::String, QmlValue::String(String::new()))
            .with_property("state", PropertyKind::Int, QmlValue::Number(0.0))
            .with_property("active", PropertyKind::Bool, QmlValue::Bool(false))
            .with_property("ipv4", PropertyKind::String, QmlValue::String(String::new()))
            .with_method("activate", &[], "Activate the connection"),
    );

    registry.register(
        TypeMetadata::new("PolkitAgent")
            .with_property("actionId", PropertyKind::String, QmlValue::String(String::new()))
            .with_property("message", PropertyKind::String, QmlValue::String(String::new()))
            .with_property("user", PropertyKind::String, QmlValue::String(String::new()))
            .with_method("authorize", &[], "Authorize the pending request"),
    );

    registry.register(
        TypeMetadata::new("PamContext")
            .with_property("service", PropertyKind::String, QmlValue::String(String::new()))
            .with_property("user", PropertyKind::String, QmlValue::String(String::new()))
            .with_method("authenticate", &["password"], "Authenticate through PAM conversation")
            .with_signal("finished", &["result"]),
    );

    registry.register(
        TypeMetadata::new("Clipboard")
            .with_readonly_property("text", PropertyKind::String, QmlValue::String(String::new()))
            .with_readonly_property("mimeTypes", PropertyKind::List, QmlValue::Array(Vec::new()))
            .with_method("copy", &["text"], "Copy text to clipboard")
            .with_method("paste", &[], "Read clipboard text")
            .with_method("clear", &[], "Clear clipboard"),
    );

    registry.register(
        TypeMetadata::new("Greetd")
            .with_readonly_property("available", PropertyKind::Bool, QmlValue::Bool(false))
            .with_readonly_property("state", PropertyKind::Int, QmlValue::Number(0.0))
            .with_readonly_property("user", PropertyKind::String, QmlValue::String(String::new()))
            .with_method("createSession", &["user"], "Start authentication")
            .with_method("cancelSession", &[], "Cancel authentication")
            .with_method("respond", &["response"], "Respond to a prompt")
            .with_method("launch", &["command", "environment", "quit"], "Launch session")
            .with_signal("authMessage", &["message", "error", "responseRequired", "echoResponse"])
            .with_signal("authFailure", &["message"])
            .with_signal("readyToLaunch", &[])
            .with_signal("launched", &[])
            .with_signal("stateChanged", &[])
            .with_signal("userChanged", &[]),
    );
    registry.register(
        TypeMetadata::new("GreetdState")
            .with_method("toString", &["value"], "Human-readable state"),
    );
    registry.register(
        TypeMetadata::new("PowerProfiles")
            .with_property("profile", PropertyKind::Int, QmlValue::Number(1.0))
            .with_readonly_property("hasPerformanceProfile", PropertyKind::Bool, QmlValue::Bool(false))
            .with_readonly_property("degradationReason", PropertyKind::String, QmlValue::String(String::new()))
            .with_readonly_property("holds", PropertyKind::List, QmlValue::Array(Vec::new()))
            .with_signal("profileChanged", &[])
            .with_signal("holdsChanged", &[]),
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use qml_runtime::Engine;

    #[test]
    fn registers_core_types_in_registry() {
        let mut registry = TypeRegistry::with_builtins();
        register_types(&mut registry);
        for name in [
            "PanelWindow",
            "FloatingWindow",
            "PopupWindow",
            "Variants",
            "ShellRoot",
            "ShellModel",
            "FileView",
            "Process",
            "RawLevelsParser",
            "RawLevelSource",
            "IpcHandler",
            "Mpris",
            "MprisPlayer",
            "NotificationServer",
            "UPower",
            "Pipewire",
            "SystemTrayItem",
            "DBusMenu",
            "Bluetooth",
            "BluetoothDevice",
            "NetworkConnection",
            "PolkitAgent",
            "PamContext",
            "Clipboard",
        ] {
            assert!(registry.contains(name), "missing type {name}");
        }
        let panel = registry.get("PanelWindow").unwrap();
        assert!(panel.property("implicitHeight").is_some());
        assert!(panel.property("namespace").is_some());
        let process = registry.get("Process").unwrap();
        assert!(process.property("command").is_some());
        assert!(process.property("running").is_some());
        let fileview = registry.get("FileView").unwrap();
        assert!(fileview.property("text").unwrap().readonly);
        assert!(fileview.methods.iter().any(|m| m.name == "reload"));
        let rls = registry.get("RawLevelSource").unwrap();
        assert_eq!(rls.property("bands").unwrap().default, QmlValue::Number(128.0));
    }

    #[test]
    fn engine_loads_qml_with_registered_types() {
        let mut engine = Engine::new_lenient();
        register_engine_types(&mut engine);
        let root = engine
            .load_str(
                r#"
                import Quickshell
                PanelWindow {
                    namespace: "kani-bar"
                    implicitHeight: 32
                    focusable: true
                    visible: true
                }
                "#,
            )
            .unwrap();
        assert_eq!(engine.type_name(root), Some("PanelWindow"));
        assert_eq!(
            engine.get_property(root, "namespace").unwrap(),
            QmlValue::String("kani-bar".into())
        );
        assert_eq!(engine.get_property(root, "implicitHeight").unwrap(), QmlValue::Number(32.0));
        assert_eq!(engine.get_property(root, "focusable").unwrap(), QmlValue::Bool(true));

        let file_root = engine
            .load_str(
                r#"
                import Quickshell.Io
                FileView {
                    path: "/tmp/example.txt"
                    watchChanges: true
                    preload: false
                }
                "#,
            )
            .unwrap();
        assert_eq!(engine.type_name(file_root), Some("FileView"));
        assert_eq!(
            engine.get_property(file_root, "path").unwrap(),
            QmlValue::String("/tmp/example.txt".into())
        );
        assert_eq!(engine.get_property(file_root, "watchChanges").unwrap(), QmlValue::Bool(true));

        let process_root = engine
            .load_str(
                r#"
                import Quickshell.Io
                Process {
                    running: false
                    command: ["echo", "hi"]
                    clearEnvironment: true
                }
                "#,
            )
            .unwrap();
        assert_eq!(engine.type_name(process_root), Some("Process"));
        assert_eq!(
            engine.get_property(process_root, "command").unwrap(),
            QmlValue::Array(vec![
                QmlValue::String("echo".into()),
                QmlValue::String("hi".into())
            ])
        );
        assert_eq!(engine.get_property(process_root, "clearEnvironment").unwrap(), QmlValue::Bool(true));
    }
}
