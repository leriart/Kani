// SPDX-License-Identifier: AGPL-3.0-only
use kani_host::{HeadlessShell, HostInputState};
use kani_runtime::{InputModifiers, PointerButton, RuntimeConfig};
use kani_session::ScreenInfo;
use kani_wayland::{
    AxisSource, BTN_LEFT, CompositorEvent, FocusTarget, KeyState, PointerAxis, TouchEvent,
};

const SHELL: &str = r##"
import QtQuick
import Quickshell
import Quickshell.Wayland

ShellRoot {
    PanelWindow {
        id: panel
        implicitWidth: 240
        implicitHeight: 120
        color: "#101010"
        anchors { top: true; left: true; right: true }
        property int clicks: 0
        property int wheelCount: 0
        property int shortcutCount: 0
        property int entered: 0
        MouseArea {
            id: area
            anchors.fill: parent
            hoverEnabled: true
            onClicked: panel.clicks++
            onWheel: (wheel) => panel.wheelCount++
            onEntered: panel.entered++
        }
        TextInput {
            id: entry
            x: 10; y: 80; width: 120; height: 30
        }
        Shortcut {
            sequence: "Ctrl+A"
            onActivated: panel.shortcutCount++
        }
    }
}
"##;

fn number(shell: &HeadlessShell, object: kani_runtime::ObjectId, property: &str) -> f64 {
    shell
        .runtime()
        .engine()
        .get_property(object, property)
        .unwrap_or_else(|_| panic!("property {property} missing"))
        .as_f64()
        .unwrap_or_else(|| panic!("property {property} not numeric"))
}

fn string(shell: &HeadlessShell, object: kani_runtime::ObjectId, property: &str) -> String {
    shell
        .runtime()
        .engine()
        .get_property(object, property)
        .unwrap_or_else(|_| panic!("property {property} missing"))
        .to_js_string()
}

fn click_frame(shell: &mut HeadlessShell, surface: kani_wayland::SurfaceId, x: f64, y: f64) {
    shell.send_input_event(CompositorEvent::PointerEnter {
        target: FocusTarget::Surface(surface),
        x,
        y,
    });
    shell.send_input_event(CompositorEvent::PointerMotion { x, y });
    shell.send_input_event(CompositorEvent::PointerButton {
        button: BTN_LEFT,
        state: KeyState::Pressed,
        time: 1,
        serial: 1,
    });
    shell.send_input_event(CompositorEvent::PointerButton {
        button: BTN_LEFT,
        state: KeyState::Released,
        time: 2,
        serial: 2,
    });
    shell.send_input_event(CompositorEvent::PointerFrame);
}

#[test]
fn host_routes_synthetic_wayland_pointer_touch_wheel_and_keyboard() {
    let screens = vec![ScreenInfo::new("DP-1", 800, 600, 1.5).primary()];
    let mut shell = HeadlessShell::new(RuntimeConfig::isolated(), screens);
    shell.load_str(SHELL).expect("shell loads");
    assert!(shell.runtime().diagnostics().is_empty(), "{:?}", shell.runtime().diagnostics());
    let (window, panel) = shell
        .window_objects()
        .iter()
        .next()
        .map(|(window, object)| (*window, *object))
        .expect("panel window");
    shell
        .runtime_mut()
        .engine_mut()
        .set_property(panel, "width", 240.0)
        .unwrap();
    shell
        .runtime_mut()
        .engine_mut()
        .set_property(panel, "height", 120.0)
        .unwrap();
    shell.runtime_mut().flush();
    let surface = shell
        .session()
        .window(window)
        .and_then(|record| record.surface)
        .expect("panel surface");
    shell.send_input_event(CompositorEvent::LayerConfigure {
        surface,
        serial: 1,
        width: 240,
        height: 120,
    });
    let entry = shell
        .runtime()
        .engine()
        .object_ids()
        .into_iter()
        .find(|id| {
            shell
                .runtime()
                .engine()
                .object(*id)
                .and_then(|obj| obj.id_name.as_deref())
                == Some("entry")
        })
        .expect("entry id");

    // Pointer enter, hover, button press/release and frame -> MouseArea click.
    click_frame(&mut shell, surface, 30.0, 30.0);
    assert_eq!(number(&shell, panel, "clicks"), 1.0);
    assert_eq!(number(&shell, panel, "entered"), 1.0);
    assert_eq!(shell.input_state().pressed_buttons(), 0);

    // Wheel routed through the same surface/window at logical coords.
    shell.send_input_event(CompositorEvent::PointerAxis {
        time: 3,
        axis: PointerAxis::VerticalScroll,
        value: 1.0,
        source: AxisSource::Wheel,
        discrete: Some(1),
    });
    shell.send_input_event(CompositorEvent::PointerFrame);
    assert_eq!(number(&shell, panel, "wheelCount"), 1.0);

    // Touch down/up corresponds to a click on the MouseArea.
    shell.send_input_event(CompositorEvent::Touch(TouchEvent::Down {
        id: 7,
        target: FocusTarget::Surface(surface),
        x: 40.0,
        y: 40.0,
        time: 10,
        serial: 3,
    }));
    shell.send_input_event(CompositorEvent::Touch(TouchEvent::Up {
        id: 7,
        time: 11,
        serial: 4,
    }));
    shell.send_input_event(CompositorEvent::Touch(TouchEvent::Frame { time: 12 }));
    assert_eq!(number(&shell, panel, "clicks"), 2.0);

    // Click the TextInput, then type through the Wayland/XKB keyboard path.
    click_frame(&mut shell, surface, 40.0, 90.0);
    shell.send_input_event(CompositorEvent::KeyboardEnter {
        target: FocusTarget::Surface(surface),
    });
    shell.send_input_event(CompositorEvent::Key {
        key: 30, // evdev KEY_A in the built-in US fallback keymap
        state: KeyState::Pressed,
        time: 20,
        serial: 5,
    });
    shell.send_input_event(CompositorEvent::Key {
        key: 30,
        state: KeyState::Released,
        time: 21,
        serial: 6,
    });
    assert_eq!(string(&shell, entry, "text"), "a");

    // Ctrl modifier state flows from wl_keyboard.modifiers into Shortcut.
    shell.send_input_event(CompositorEvent::KeyboardModifiers {
        serial: 7,
        depressed: 0x04, // XKB_CONTROL
        latched: 0,
        locked: 0,
        group: 0,
    });
    shell.send_input_event(CompositorEvent::Key {
        key: 30,
        state: KeyState::Pressed,
        time: 30,
        serial: 8,
    });
    shell.send_input_event(CompositorEvent::Key {
        key: 30,
        state: KeyState::Released,
        time: 31,
        serial: 9,
    });
    assert_eq!(number(&shell, panel, "shortcutCount"), 1.0);
}

#[test]
fn host_key_and_pointer_mapping_helpers() {
    let mut state = HostInputState::default();
    assert_eq!(state.active_pointer_surface(), None);
    state.reset();
    assert_eq!(state.pressed_buttons(), 0);
    assert_eq!(
        kani_host::pointer_button_from_evdev(BTN_LEFT),
        Some(PointerButton::Left)
    );
    let mut xkb = kani_wayland::Modifiers::NONE;
    xkb.shift = true;
    xkb.ctrl = true;
    let mods = kani_host::modifier_mask_from_xkb(&xkb);
    assert!(mods.contains(InputModifiers::SHIFT));
    assert!(mods.contains(InputModifiers::CTRL));
}
