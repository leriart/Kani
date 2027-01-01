use kani_host::HeadlessShell;
use kani_runtime::{RuntimeConfig, X11HeadlessAction};
use kani_session::ScreenInfo;

#[test]
fn headless_host_exposes_qml_x11_panels_and_actions() {
    let screens = vec![ScreenInfo::new("DP-1", 1920, 1080, 1.0).primary()];
    let mut host = HeadlessShell::new(RuntimeConfig::isolated(), screens);
    host.load_str(
        r#"
        import QtQuick
        import Quickshell
        import Quickshell.X11

        ShellRoot {
            id: root
            XPanelWindow {
                id: panel
                anchors {
                    top: true
                    left: true
                    right: true
                }
                implicitHeight: 34
                exclusiveZone: 34
            }
        }
        "#,
    )
    .unwrap();
    host.tick(16.0);
    assert!(host.runtime().runtime().diagnostics().is_empty());

    let state = host.x11_backend();
    assert_eq!(state.panels.len(), 1);
    let panel = state.panels.values().next().unwrap();
    assert!(panel.initialized);
    assert_eq!(panel.width, 1920);
    assert_eq!(panel.height, 34);
    assert_eq!(panel.exclusive_zone, 34);
    let window_id = panel.window_id;
    assert_eq!(
        state
            .windows
            .get(&window_id)
            .map(|window| window.window_type.as_str()),
        Some("dock")
    );
    assert!(state.windows.values().any(|window| window.mapped));
    drop(state);
    let actions = host.x11_take_actions();
    assert!(
        actions
            .iter()
            .any(|action| matches!(action, X11HeadlessAction::CreateWindow { .. }))
    );
    assert!(
        actions
            .iter()
            .any(|action| matches!(action, X11HeadlessAction::MapWindow { .. }))
    );
    // Nothing connects to a real X11 display in the headless host.
    assert!(!host.x11_backend().connected);
}
