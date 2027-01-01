use kani_runtime::{
    ClipboardSelection, Runtime, RuntimeConfig, WaylandProtocolAction, WaylandProtocolEvent,
};
use qml_runtime::{ObjectId, QmlValue};

fn find_id(runtime: &Runtime, id_name: &str) -> ObjectId {
    runtime
        .engine()
        .object_ids()
        .into_iter()
        .find(|id| {
            runtime
                .engine()
                .object(*id)
                .and_then(|object| object.id_name.as_deref())
                == Some(id_name)
        })
        .unwrap_or_else(|| panic!("id {id_name} not found"))
}

fn prop(runtime: &Runtime, object: ObjectId, name: &str) -> QmlValue {
    runtime.engine().get_property(object, name).unwrap()
}

fn text(runtime: &Runtime, object: ObjectId, name: &str) -> String {
    prop(runtime, object, name).to_js_string()
}

fn num(runtime: &Runtime, object: ObjectId, name: &str) -> f64 {
    prop(runtime, object, name).as_f64().unwrap_or(0.0)
}

fn flag(runtime: &Runtime, object: ObjectId, name: &str) -> bool {
    prop(runtime, object, name).is_truthy()
}

const SHELL: &str = r#"
import QtQuick
import Quickshell
import Quickshell.Wayland
import Quickshell.Hyprland

Item {
    id: root
    property int pressCount: 0
    property int releaseCount: 0
    property int cancelCount: 0
    property int idleChanges: 0

    PanelWindow {
        id: win
        visible: true
        width: 320
        height: 180
        BackgroundEffect.blurRegion: Region { x: 4; y: 5; width: 100; height: 50 }
    }
    ScreencopyView {
        id: capture
        captureSource: Quickshell.screens[0]
        live: true
        paintCursor: true
    }
    IdleInhibitor {
        id: inhibitor
        window: win
        enabled: true
    }
    IdleMonitor {
        id: monitor
        timeout: 500
        enabled: true
        Connections { target: monitor; function onIsIdleChanged() { root.idleChanges += 1 } }
    }
    ShortcutInhibitor {
        id: shortcutInhibitor
        window: win
        enabled: true
        Connections { target: shortcutInhibitor; function onCancelled() { root.cancelCount += 1 } }
    }
    ScreenCorner { id: corner; corner: "bottomRight"; size: 22 }
    GlobalShortcut {
        id: shortcut
        appid: "org.test"
        name: "toggle"
        description: "Toggle"
        triggerDescription: "SUPER+T"
    }
    Connections {
        target: shortcut
        function onPressed() { root.pressCount += 1 }
        function onReleased() { root.releaseCount += 1 }
    }
    WlSessionLock {
        id: lock
        locked: false
        surface: Component { Rectangle { color: "black" } }
    }
    function captureNow() { capture.captureFrame() }
    function copyText(v) { Clipboard.copy(v) }
    function selectText(v) { Clipboard.select(v) }
    function clearHistory() { ClipboardHistory.clear() }
    function unlock() { lock.unlock() }
    function applyClipboard() { return Clipboard.text }
}
"#;

#[test]
fn runtime_emits_protocol_actions_for_wayland_qml_objects() {
    let screens = vec![kani_runtime::Screen::new("DP-1", 800, 600, 1.0, true)];
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated().with_screens(screens));
    let root = runtime.load_str(SHELL).unwrap();
    assert!(runtime.diagnostics().is_empty(), "{:?}", runtime.diagnostics());
    runtime.engine_mut().flush();
    runtime.engine_mut().invoke(root, "captureNow", vec![]).unwrap();
    runtime.engine_mut().invoke(root, "copyText", vec![QmlValue::String("hello".into())]).unwrap();
    runtime.engine_mut().invoke(root, "selectText", vec![QmlValue::String("primary".into())]).unwrap();
    runtime.engine_mut().flush();

    let actions = runtime.wayland_actions();
    assert!(actions.iter().any(|a| matches!(a, WaylandProtocolAction::ClipboardCopy { text, selection: ClipboardSelection::Clipboard } if text == "hello")), "{actions:?}");
    assert!(actions.iter().any(|a| matches!(a, WaylandProtocolAction::ClipboardCopy { text, selection: ClipboardSelection::Primary } if text == "primary")), "{actions:?}");
    assert!(actions.iter().any(|a| matches!(a, WaylandProtocolAction::ScreencopyRequest { paint_cursor: true, live: true, .. })), "{actions:?}");
    assert!(actions.iter().any(|a| matches!(a, WaylandProtocolAction::IdleInhibit { active: true, .. })), "{actions:?}");
    assert!(actions.iter().any(|a| matches!(a, WaylandProtocolAction::IdleMonitor { timeout_ms: 500, enabled: true, .. })), "{actions:?}");
    assert!(actions.iter().any(|a| matches!(a, WaylandProtocolAction::ShortcutInhibit { active: true, .. })), "{actions:?}");
    assert!(actions.iter().any(|a| matches!(a, WaylandProtocolAction::ScreenCorner { corner, size: 22, active: true, .. } if corner == "bottomRight")), "{actions:?}");
    assert!(actions.iter().any(|a| matches!(a, WaylandProtocolAction::BackgroundEffect { enabled: true, blur_rects, .. } if !blur_rects.is_empty())), "{actions:?}");
    assert!(actions.iter().any(|a| matches!(a, WaylandProtocolAction::GlobalShortcutBind { name, trigger, .. } if name == "toggle" && trigger == "SUPER+T")), "{actions:?}");

    // Trigger a global shortcut press state action.
    let shortcut_id = find_id(&runtime, "shortcut");
    runtime.engine_mut().invoke(shortcut_id, "press", vec![]).unwrap();
    runtime.engine_mut().flush();
    let actions = runtime.wayland_take_actions();
    assert!(actions.iter().any(|a| matches!(a, WaylandProtocolAction::GlobalShortcutState { name, pressed: true, .. } if name == "toggle")), "{actions:?}");

    // Clear history triggers a history-clear action.
    runtime.engine_mut().invoke(root, "clearHistory", vec![]).unwrap();
    let actions = runtime.wayland_actions();
    assert!(actions.iter().any(|a| matches!(a, WaylandProtocolAction::ClipboardHistoryClear)), "{actions:?}");
}

#[test]
fn runtime_applies_protocol_events_to_qml_and_releases_on_unload() {
    let screens = vec![kani_runtime::Screen::new("DP-1", 800, 600, 1.0, true)];
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated().with_screens(screens));
    let root = runtime.load_str(SHELL).unwrap();
    runtime.engine_mut().flush();
    let capture = find_id(&runtime, "capture");
    let monitor = find_id(&runtime, "monitor");
    let inhibitor = find_id(&runtime, "inhibitor");
    let shortcut_inhibitor = find_id(&runtime, "shortcutInhibitor");
    let lock = find_id(&runtime, "lock");
    let shortcut = find_id(&runtime, "shortcut");
    let win = find_id(&runtime, "win");
    let _ = runtime.wayland_take_actions();

    // Clipboard event updates Clipboard/ClipboardHistory/Quickshell.
    runtime.apply_wayland_protocol_event(WaylandProtocolEvent::Clipboard {
        selection: ClipboardSelection::Clipboard,
        text: "from-wayland".into(),
        mime_types: vec!["text/plain".into()],
        history: vec!["from-wayland".into(), "older".into()],
    });
    runtime.engine_mut().flush();
    let clipboard = runtime.engine().global_value("Clipboard").unwrap().as_object().unwrap();
    assert_eq!(text(&runtime, clipboard, "text"), "from-wayland");
    assert_eq!(runtime.clipboard_text(), "from-wayland");
    let history = runtime.engine().global_value("ClipboardHistory").unwrap().as_object().unwrap();
    assert_eq!(num(&runtime, history, "count"), 2.0);

    runtime.apply_wayland_protocol_event(WaylandProtocolEvent::Clipboard {
        selection: ClipboardSelection::Primary,
        text: "primary-live".into(),
        mime_types: Vec::new(),
        history: Vec::new(),
    });
    runtime.engine_mut().flush();
    assert_eq!(text(&runtime, clipboard, "selectionText"), "primary-live");
    runtime.apply_wayland_protocol_event(WaylandProtocolEvent::ClipboardCleared {
        selection: ClipboardSelection::Primary,
    });
    runtime.engine_mut().flush();
    assert_eq!(text(&runtime, clipboard, "selectionText"), "");

    // Screencopy frame event updates sourceSize/hasContent.
    runtime.apply_wayland_protocol_event(WaylandProtocolEvent::ScreencopyFrame {
        object: capture.0,
        width: 640,
        height: 360,
        has_content: true,
        stopped: false,
    });
    runtime.engine_mut().flush();
    assert!(flag(&runtime, capture, "hasContent"));
    let size = prop(&runtime, capture, "sourceSize");
    assert_eq!(size.as_f64(), None);
    let map = match size { QmlValue::Map(map) => map, _ => panic!("size map") };
    assert_eq!(map.get("width").and_then(QmlValue::as_f64), Some(640.0));
    assert_eq!(map.get("height").and_then(QmlValue::as_f64), Some(360.0));

    // Idle and shortcut inhibitor events.
    runtime.apply_wayland_protocol_event(WaylandProtocolEvent::IdleMonitor { object: monitor.0, idle: true });
    runtime.apply_wayland_protocol_event(WaylandProtocolEvent::ShortcutInhibitor { object: shortcut_inhibitor.0, active: false });
    runtime.apply_wayland_protocol_event(WaylandProtocolEvent::IdleInhibitor { object: inhibitor.0, active: false });
    runtime.engine_mut().flush();
    assert!(flag(&runtime, monitor, "isIdle"));
    assert!(num(&runtime, root, "idleChanges") >= 1.0);
    assert!(!flag(&runtime, shortcut_inhibitor, "active"));
    assert!(num(&runtime, root, "cancelCount") >= 1.0);
    assert!(!flag(&runtime, inhibitor, "inhibiting"));

    // Session lock event updates QML lock + creates surfaces, unlock destroys them.
    runtime.apply_wayland_protocol_event(WaylandProtocolEvent::SessionLock {
        locked: true,
        secure: true,
        phase: "Locked".into(),
        serial: Some(1),
    });
    runtime.engine_mut().flush();
    assert!(flag(&runtime, lock, "locked"));
    assert!(flag(&runtime, lock, "secure"));
    let surfaces: Vec<_> = runtime
        .engine()
        .object_ids()
        .into_iter()
        .filter(|id| runtime.engine().type_name(*id) == Some("WlSessionLockSurface"))
        .collect();
    assert_eq!(surfaces.len(), 1);
    runtime.apply_wayland_protocol_event(WaylandProtocolEvent::SessionLock {
        locked: false,
        secure: false,
        phase: "Finished".into(),
        serial: None,
    });
    runtime.engine_mut().flush();
    assert!(!flag(&runtime, lock, "locked"));
    let live_surfaces = runtime
        .engine()
        .object_ids()
        .into_iter()
        .filter(|id| {
            runtime.engine().type_name(*id) == Some("WlSessionLockSurface")
                && runtime.engine().object(*id).is_some_and(|o| !o.destroyed)
        })
        .count();
    assert_eq!(live_surfaces, 0);

    // Global shortcut event updates pressed and emits signals.
    runtime.apply_wayland_protocol_event(WaylandProtocolEvent::GlobalShortcut {
        object: shortcut.0,
        name: "toggle".into(),
        pressed: true,
        phase: "Bound".into(),
    });
    runtime.apply_wayland_protocol_event(WaylandProtocolEvent::GlobalShortcut {
        object: shortcut.0,
        name: "toggle".into(),
        pressed: false,
        phase: "Bound".into(),
    });
    runtime.engine_mut().flush();
    assert_eq!(num(&runtime, root, "pressCount"), 1.0);
    assert_eq!(num(&runtime, root, "releaseCount"), 1.0);
    assert!(!flag(&runtime, shortcut, "pressed"));

    // Background effect event updates properties.
    let bg = runtime.engine().group_object(win, "BackgroundEffect").unwrap();
    runtime.apply_wayland_protocol_event(WaylandProtocolEvent::BackgroundEffect {
        object: bg.0,
        active: false,
    });
    runtime.engine_mut().flush();
    assert!(!flag(&runtime, bg, "active"));
    assert!(!flag(&runtime, bg, "enabled"));

    // Re-enable and unload; destroy/reload cleanup emits release actions.
    runtime.engine_mut().set_property(win, "visible", QmlValue::Bool(true)).unwrap();
    runtime.engine_mut().set_property(inhibitor, "enabled", QmlValue::Bool(false)).unwrap();
    runtime.engine_mut().set_property(inhibitor, "enabled", QmlValue::Bool(true)).unwrap();
    runtime.engine_mut().set_property(shortcut_inhibitor, "enabled", QmlValue::Bool(false)).unwrap();
    runtime.engine_mut().set_property(shortcut_inhibitor, "enabled", QmlValue::Bool(true)).unwrap();
    runtime.engine_mut().set_property(lock, "locked", QmlValue::Bool(true)).unwrap();
    runtime.engine_mut().flush();
    let _ = runtime.wayland_take_actions();
    runtime.unload_root();
    let actions = runtime.wayland_take_actions();
    assert!(actions.iter().any(|a| matches!(a, WaylandProtocolAction::IdleInhibit { active: false, .. })), "{actions:?}");
    assert!(actions.iter().any(|a| matches!(a, WaylandProtocolAction::ShortcutInhibit { active: false, .. })), "{actions:?}");
    assert!(actions.iter().any(|a| matches!(a, WaylandProtocolAction::IdleMonitorDestroy { .. })), "{actions:?}");
    assert!(actions.iter().any(|a| matches!(a, WaylandProtocolAction::GlobalShortcutUnbind { name, .. } if name == "toggle")), "{actions:?}");
    assert!(actions.iter().any(|a| matches!(a, WaylandProtocolAction::BackgroundEffectDestroyed { .. })), "{actions:?}");
    assert!(actions.iter().any(|a| matches!(a, WaylandProtocolAction::ScreenCorner { active: false, .. })), "{actions:?}");
    assert!(actions.iter().any(|a| matches!(a, WaylandProtocolAction::SessionUnlock)), "{actions:?}");
}

#[test]
fn runtime_text_input_focus_actions_and_events() {
    let screens = vec![kani_runtime::Screen::new("DP-1", 640, 480, 1.0, true)];
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated().with_screens(screens));
    let root = runtime
        .load_str(
            r#"
            import QtQuick
            Item {
                id: root
                width: 640; height: 480
                TextInput { id: input; x: 10; y: 20; width: 200; height: 30; text: "abc"; cursorPosition: 3 }
                function focusInput() { input.forceActiveFocus() }
            }
            "#,
        )
        .unwrap();
    assert!(runtime.diagnostics().is_empty(), "{:?}", runtime.diagnostics());
    runtime.engine_mut().invoke(root, "focusInput", vec![]).unwrap();
    runtime.engine_mut().flush();
    let actions = runtime.wayland_actions();
    assert!(
        actions.iter().any(|a| matches!(
            a,
            WaylandProtocolAction::TextInputEnable {
                surrounding: Some(text),
                cursor: 3,
                cursor_rect: Some([10.0, 20.0, 200.0, 30.0]),
                ..
            } if text == "abc"
        )),
        "{actions:?}"
    );

    // Local text/cursor edits emit a TextInputUpdate action.
    let input = find_id(&runtime, "input");
    runtime.engine_mut().set_property(input, "text", QmlValue::String("abcd".into())).unwrap();
    runtime.engine_mut().set_property(input, "cursorPosition", QmlValue::Number(4.0)).unwrap();
    runtime.engine_mut().flush();
    let actions = runtime.wayland_take_actions();
    assert!(
        actions.iter().any(|a| matches!(
            a,
            WaylandProtocolAction::TextInputUpdate {
                surrounding: Some(text),
                cursor: 4,
                ..
            } if text == "abcd"
        )),
        "{actions:?}"
    );

    // Compositor commit/preedit updates the focused TextInput and backend state.
    runtime.apply_wayland_protocol_event(WaylandProtocolEvent::TextInput {
        enabled: true,
        preedit: Some("pre".into()),
        commit: Some("!".into()),
        delete: Some((1, 0)),
        surrounding_text: Some("abc".into()),
    });
    runtime.engine_mut().flush();
    let input = find_id(&runtime, "input");
    assert_eq!(text(&runtime, input, "text"), "abc!");
    assert_eq!(text(&runtime, input, "preeditText"), "pre");
    assert_eq!(text(&runtime, input, "surroundingText"), "abc");
    let state = runtime.wayland_protocol_state();
    assert!(state.text_input_enabled);
    assert_eq!(state.text_input_preedit.as_deref(), Some("pre"));
    assert_eq!(state.text_input_committed, vec!["!".to_string()]);

    // Unloading releases the active text input.
    let _ = runtime.wayland_take_actions();
    runtime.unload_root();
    let actions = runtime.wayland_take_actions();
    assert!(
        actions
            .iter()
            .any(|a| matches!(a, WaylandProtocolAction::TextInputDisable)),
        "{actions:?}"
    );
}

#[test]
fn clipboard_copy_before_first_flush_still_emits_protocol_action() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    let root = runtime
        .load_str("import QtQuick\nimport Quickshell\nItem { function copyNow() { Clipboard.copy(\"early\") } }")
        .unwrap();
    runtime.engine_mut().invoke(root, "copyNow", vec![]).unwrap();
    let actions = runtime.wayland_actions();
    assert!(
        actions.iter().any(|a| matches!(
            a,
            WaylandProtocolAction::ClipboardCopy { text, selection: ClipboardSelection::Clipboard }
                if text == "early"
        )),
        "{actions:?}"
    );
}
