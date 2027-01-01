use kani_host::HeadlessShell;
use kani_runtime::{RuntimeConfig, WaylandProtocolEvent};
use kani_session::protocols::{
    CapturePhase, GlobalShortcutPhase, IdlePhase, LockSurfaceSpec, SessionLockPhase,
};
use kani_session::{ScreenInfo, SessionProtocolContract};
use kani_runtime::{ObjectId, QmlValue};

const SHELL: &str = r#"
import QtQuick
import Quickshell
import Quickshell.Wayland
import Quickshell.Hyprland

ShellRoot {
    id: root
    property int pressCount: 0
    property int releaseCount: 0

    PanelWindow {
        id: bar
        visible: true
        width: 400; height: 32
        exclusiveZone: 32
        BackgroundEffect.blurRegion: Region { x: 0; y: 0; width: 100; height: 32 }
    }
    ScreencopyView {
        id: capture
        captureSource: Quickshell.screens[0]
        live: true
        paintCursor: true
    }
    IdleInhibitor {
        id: inhibitor
        window: bar
        enabled: true
    }
    IdleMonitor {
        id: monitor
        timeout: 750
        enabled: true
    }
    ShortcutInhibitor {
        id: shortcutInhibitor
        window: bar
        enabled: true
    }
    WlSessionLock {
        id: lock
        locked: true
        surface: Component { Rectangle { color: "black" } }
    }
    ScreenCorner { id: corner; corner: "topRight"; size: 24 }
    GlobalShortcut {
        id: shortcut
        name: "toggle"
        description: "Toggle"
        triggerDescription: "SUPER+T"
    }
    Connections {
        target: shortcut
        function onPressed() { root.pressCount += 1 }
        function onReleased() { root.releaseCount += 1 }
    }
    function captureNow() { capture.captureFrame() }
    function copyText(v) { Clipboard.copy(v) }
    function selectText(v) { Clipboard.select(v) }
    function clearSelection() { Clipboard.clearSelection() }
    function pressShortcut() { shortcut.press() }
    function releaseShortcut() { shortcut.release() }
    function unlockNow() { lock.unlock() }
    function stopCapture() { capture.destroyContextWithUpdate() }
}
"#;

fn find_id(shell: &HeadlessShell, id_name: &str) -> ObjectId {
    let engine = shell.runtime().engine();
    engine
        .object_ids()
        .into_iter()
        .find(|id| {
            engine
                .object(*id)
                .and_then(|object| object.id_name.as_deref())
                == Some(id_name)
        })
        .unwrap_or_else(|| panic!("id {id_name} not found"))
}

#[test]
fn headless_host_routes_wayland_actions_and_events() {
    let screens = vec![
        ScreenInfo::new("DP-1", 1280, 720, 1.0).primary(),
        ScreenInfo::new("HDMI-A-1", 1920, 1080, 1.0),
    ];
    let mut host = HeadlessShell::new(RuntimeConfig::isolated(), screens);
    host.load_str(SHELL).expect("shell loads");
    assert!(
        host.runtime().runtime().diagnostics().is_empty(),
        "{:?}",
        host.runtime().runtime().diagnostics()
    );
    // Initial flush/pump routed protocol actions.
    let contract = host.protocol_contract();
    assert_eq!(contract.lock().phase(), SessionLockPhase::Locked);
    assert_eq!(contract.lock().surfaces().count(), 2);
    assert!(contract.idle_inhibit().is_inhibited());
    assert_eq!(contract.idle_monitor().notifications().count(), 1);
    assert_eq!(contract.shortcut_inhibit().inhibitors().count(), 1);
    assert_eq!(contract.background_effect().effects_count(), 1);
    assert_eq!(contract.screen_corners().specs().count(), 1);
    assert!(contract
        .global_shortcuts()
        .shortcut_by_name("toggle")
        .is_some());
    assert_eq!(contract.capture().requests().count(), 1);
    let capture_req = contract.capture().requests().next().unwrap();
    assert_eq!(capture_req.phase, CapturePhase::FrameReady);
    assert_eq!(capture_req.target.output_name(), Some("DP-1"));
    // Window plan includes lock surfaces + corner + manifest panel.
    assert!(host.report().session_windows >= 4, "{:?}", host.report());

    // Runtime ScreencopyView received the synthetic frame event.
    let capture_obj = find_id(&host, "capture");
    assert!(host
        .runtime()
        .engine()
        .get_property(capture_obj, "hasContent")
        .unwrap()
        .is_truthy());
    let size = host
        .runtime()
        .engine()
        .get_property(capture_obj, "sourceSize")
        .unwrap();
    if let QmlValue::Map(map) = size {
        assert_eq!(map.get("width").and_then(QmlValue::as_f64), Some(1280.0));
        assert_eq!(map.get("height").and_then(QmlValue::as_f64), Some(720.0));
    } else {
        panic!("sourceSize map expected");
    }

    // Clipboard actions route into the headless compositor state.
    let root = find_id(&host, "root");
    host.runtime_mut()
        .runtime_mut()
        .engine_mut()
        .invoke(root, "copyText", vec![QmlValue::String("hello-host".into())])
        .unwrap();
    host.tick(16.0);
    assert_eq!(
        host.session()
            .backend()
            .state()
            .clipboard()
            .paste_text(kani_wayland::SelectionKind::Clipboard)
            .as_deref(),
        Some("hello-host")
    );
    host.runtime_mut()
        .runtime_mut()
        .engine_mut()
        .invoke(root, "selectText", vec![QmlValue::String("primary-host".into())])
        .unwrap();
    host.tick(16.0);
    assert_eq!(
        host.session()
            .backend()
            .state()
            .clipboard()
            .paste_text(kani_wayland::SelectionKind::Primary)
            .as_deref(),
        Some("primary-host")
    );

    // Global shortcut press/release route into contract signals and back to QML.
    host.runtime_mut()
        .runtime_mut()
        .engine_mut()
        .invoke(root, "pressShortcut", vec![])
        .unwrap();
    host.tick(16.0);
    let shortcut = host
        .protocol_contract()
        .global_shortcuts()
        .shortcut_by_name("toggle")
        .unwrap();
    assert!(shortcut.pressed);
    assert_eq!(shortcut.phase, GlobalShortcutPhase::Bound);
    host.runtime_mut()
        .runtime_mut()
        .engine_mut()
        .invoke(root, "releaseShortcut", vec![])
        .unwrap();
    host.tick(16.0);
    assert!(!host
        .protocol_contract()
        .global_shortcuts()
        .shortcut_by_name("toggle")
        .unwrap()
        .pressed);

    // Live-to-QML event propagation.
    host.runtime_mut()
        .runtime_mut()
        .engine_mut()
        .set_property(root, "pressCount", QmlValue::Number(0.0))
        .unwrap();
    host.runtime_mut()
        .runtime_mut()
        .engine_mut()
        .set_property(root, "releaseCount", QmlValue::Number(0.0))
        .unwrap();
    let monitor = find_id(&host, "monitor");
    let inhibitor = find_id(&host, "inhibitor");
    let shortcut_inhibitor = find_id(&host, "shortcutInhibitor");
    let lock = find_id(&host, "lock");
    let shortcut_obj = find_id(&host, "shortcut");
    let runtime = host.runtime_mut().runtime_mut();
    runtime.apply_wayland_protocol_event(WaylandProtocolEvent::ScreencopyFrame {
        object: capture_obj.0,
        width: 640,
        height: 360,
        has_content: true,
        stopped: false,
    });
    runtime.apply_wayland_protocol_event(WaylandProtocolEvent::IdleMonitor {
        object: monitor.0,
        idle: true,
    });
    runtime.apply_wayland_protocol_event(WaylandProtocolEvent::IdleInhibitor {
        object: inhibitor.0,
        active: false,
    });
    runtime.apply_wayland_protocol_event(WaylandProtocolEvent::ShortcutInhibitor {
        object: shortcut_inhibitor.0,
        active: false,
    });
    runtime.apply_wayland_protocol_event(WaylandProtocolEvent::GlobalShortcut {
        object: shortcut_obj.0,
        name: "toggle".into(),
        pressed: true,
        phase: "Bound".into(),
    });
    runtime.apply_wayland_protocol_event(WaylandProtocolEvent::GlobalShortcut {
        object: shortcut_obj.0,
        name: "toggle".into(),
        pressed: false,
        phase: "Bound".into(),
    });
    runtime.engine_mut().flush();
    let engine = runtime.engine();
    assert!(engine.get_property(monitor, "isIdle").unwrap().is_truthy());
    assert!(!engine.get_property(inhibitor, "inhibiting").unwrap().is_truthy());
    assert!(!engine.get_property(shortcut_inhibitor, "active").unwrap().is_truthy());
    assert_eq!(engine.get_property(root, "pressCount").unwrap().as_f64(), Some(1.0));
    assert_eq!(engine.get_property(root, "releaseCount").unwrap().as_f64(), Some(1.0));
    assert!(engine.get_property(lock, "locked").unwrap().is_truthy());

    // Stop capture / unlock route and clean bindings.
    host.runtime_mut()
        .runtime_mut()
        .engine_mut()
        .invoke(root, "stopCapture", vec![])
        .unwrap();
    host.runtime_mut()
        .runtime_mut()
        .engine_mut()
        .invoke(root, "unlockNow", vec![])
        .unwrap();
    host.tick(16.0);
    assert_eq!(host.protocol_contract().capture().requests().count(), 0);
    assert!(!host.protocol_contract().lock().phase().is_active());
    assert!(!host
        .runtime()
        .engine()
        .get_property(capture_obj, "hasContent")
        .unwrap()
        .is_truthy());

    // Reload releases all protocol state and session windows.
    host.load_str(
        "import QtQuick\nimport Quickshell\nPanelWindow { width: 200; height: 20; visible: true }\n",
    )
    .expect("reload");
    let contract = host.protocol_contract();
    assert!(!contract.idle_inhibit().is_inhibited());
    assert_eq!(contract.idle_monitor().notifications().count(), 0);
    assert_eq!(contract.shortcut_inhibit().inhibitors().count(), 0);
    assert_eq!(contract.background_effect().effects_count(), 0);
    assert_eq!(contract.screen_corners().specs().count(), 0);
    assert_eq!(contract.global_shortcuts().shortcuts().count(), 0);
    assert_eq!(contract.capture().requests().count(), 0);
    assert!(!contract.lock().phase().is_active());
    assert_eq!(host.report().session_windows, 1, "{:?}", host.report());
    host.shutdown().unwrap();
}

#[test]
fn headless_host_applies_explicit_protocol_contract_events() {
    let screens = vec![ScreenInfo::new("DP-1", 1920, 1080, 1.0).primary()];
    let mut host = HeadlessShell::new(RuntimeConfig::isolated(), screens.clone());
    host.session_mut().set_screens(screens);
    let mut protocols = kani_session::protocols::SessionProtocols::new();
    protocols.lock.lock(9).unwrap();
    let lock_id = protocols
        .lock
        .create_surface(LockSurfaceSpec::new(Some("DP-1".into()), 1920, 1080))
        .unwrap();
    protocols.lock.configure(lock_id, 1, 1920, 1080).unwrap();
    protocols.lock.commit(lock_id).unwrap();
    protocols.lock.locked(9).unwrap();
    let notification = protocols
        .idle_monitor
        .create_notification(Some("seat0".into()), 1000);
    protocols.idle_monitor.idled(notification);
    assert!(protocols.idle_monitor.is_idle());
    assert_eq!(
        protocols
            .idle_monitor
            .notification(notification)
            .unwrap()
            .phase,
        IdlePhase::Idled
    );
    let contract = SessionProtocolContract::from_protocols(protocols);
    let ids = host.apply_protocol_contract(contract).unwrap();
    assert_eq!(ids.len(), 1);
    assert_eq!(
        host.protocol_contract().lock().phase(),
        SessionLockPhase::Locked
    );
    assert!(host
        .protocol_contract()
        .lock()
        .surfaces()
        .all(|surface| surface.mapped));
    // Releasing contract-owned lock windows on reload/shutdown cleans up.
    host.release_protocol_bindings().unwrap();
    assert!(!host.protocol_contract().lock().phase().is_active());
    assert_eq!(host.session().windows().count(), 0);
}

#[allow(dead_code)]
fn live_host_api_compiles(host: &mut kani_host::ShellHost) {
    let _ = host.session_protocols();
    let _ = host.workspaces();
    host.activate_workspace(1, true);
    host.remove_workspace(1);
    host.create_workspace(1, "two");
    let _ = host.release_protocol_objects();
    let _ = host.apply_runtime_protocol_actions(Vec::new());
}
