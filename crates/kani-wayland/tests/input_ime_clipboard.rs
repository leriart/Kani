use kani_wayland::{
    Action, Anchors, AxisSource, ClipboardEvent, ClipboardRequest, CompositorEvent, DndAction,
    EventLoop, FocusTarget, GestureEvent, GestureKind, KeyChord, KeyState, MIME_TEXT, Modifiers,
    OfferId, PointerAxis, Preedit, SelectionKind, SelectionOwner, SurfaceId,
    TextInputEvent, TextInputRequest, TouchEvent, WindowSpec,
};

fn panel_spec() -> WindowSpec {
    WindowSpec::for_namespace("panel")
        .with_anchors(Anchors::TOP | Anchors::LEFT | Anchors::RIGHT)
        .with_size(1920, 32)
        .with_exclusive_zone(32)
}

const KEYMAP: &str = r#"
xkb_keymap {
  xkb_keycodes "evdev" {
    <ESC> = 9;
    <AE01> = 10;
    <AD01> = 24;
    <AD02> = 25;
    <AC01> = 52;
    <LFSH> = 50;
    <CAPS> = 66;
    <LCTL> = 37;
  };
  xkb_types "complete" {
    type "ONE_LEVEL" { modifiers = none; map[None] = Level1; };
    type "ALPHABETIC" { modifiers = Shift+Lock; map[None] = Level1; map[Shift] = Level2; map[Lock] = Level2; };
    type "TWO_LEVEL" { modifiers = Shift; map[None] = Level1; map[Shift] = Level2; };
  };
  xkb_symbols "test" {
    key <AD01> { type[Group1] = "ALPHABETIC", [ a, A ] };
    key <AD02> { type[Group1] = "ALPHABETIC", [ b, B ] };
    key <AC01> { [ s, S ] };
    key <AE01> { type[Group1] = "TWO_LEVEL", [ 1, exclam ] };
    key <LFSH> { [ Shift_L ] };
    key <CAPS> { [ Caps_Lock ] };
    key <LCTL> { [ Control_L ] };
    key <ESC> { [ Escape ] };
    modifier_map Shift { <LFSH> };
    modifier_map Lock { <CAPS> };
    modifier_map Control { <LCTL> };
  };
};
"#;

#[test]
fn state_keymap_pointer_touch_and_frames() {
    let mut loop_ = EventLoop::new();
    let panel = loop_.create_surface(panel_spec()).unwrap();
    let _ = loop_.take_actions();

    loop_.push_event(CompositorEvent::KeyboardKeymap {
        keymap: KEYMAP.into(),
    });
    loop_.push_event(CompositorEvent::KeyboardEnter {
        target: FocusTarget::Surface(panel),
    });
    loop_.push_event(CompositorEvent::Key {
        key: 16, // evdev 16 -> <AD01> a
        state: KeyState::Pressed,
        time: 1,
        serial: 1,
    });
    let _ = loop_.process_pending();
    let output = loop_.state().last_key_output().unwrap().clone();
    assert_eq!(output.text.as_deref(), Some("a"));
    assert!(output.matches_shortcut(&KeyChord::keysym(output.keysym, Modifiers::NONE)));

    // Shift modifier tracking through keymap keysym.
    loop_.push_event(CompositorEvent::Key {
        key: 16,
        state: KeyState::Released,
        time: 2,
        serial: 2,
    });
    loop_.push_event(CompositorEvent::Key {
        key: 42, // LFSH
        state: KeyState::Pressed,
        time: 3,
        serial: 3,
    });
    loop_.push_event(CompositorEvent::Key {
        key: 16,
        state: KeyState::Pressed,
        time: 4,
        serial: 4,
    });
    let _ = loop_.process_pending();
    assert!(loop_.state().xkb().modifiers().shift);
    assert_eq!(
        loop_.state().last_key_output().unwrap().text.as_deref(),
        Some("A")
    );

    // Pointer frame + axis + button state through the event loop.
    loop_.push_event(CompositorEvent::PointerEnter {
        target: FocusTarget::Surface(panel),
        x: 10.0,
        y: 5.0,
    });
    loop_.push_event(CompositorEvent::PointerAxis {
        time: 10,
        axis: PointerAxis::VerticalScroll,
        value: 1.0,
        source: AxisSource::Wheel,
        discrete: Some(1),
    });
    loop_.push_event(CompositorEvent::PointerFrame);
    let actions = loop_.process_pending();
    let frame = actions
        .iter()
        .find_map(|a| match a {
            Action::PointerFrame(frame) => Some(frame),
            _ => None,
        })
        .expect("pointer frame action");
    assert_eq!(frame.focus, Some(FocusTarget::Surface(panel)));
    assert_eq!(frame.position, (10.0, 5.0));
    assert_eq!(frame.axes.len(), 1);
    assert_eq!(frame.axes[0].axis, PointerAxis::VerticalScroll);
    assert_eq!(frame.axes[0].value, 1.0);

    // Input region routing uses the surface's region.
    let panel_region = loop_.state().surface(panel).unwrap().input_region.clone();
    assert!(panel_region.contains(10, 5));
    assert_eq!(
        loop_.state().hit_test_input(10.0, 5.0),
        Some(FocusTarget::Surface(panel))
    );
    loop_
        .state_mut()
        .set_input_region(panel, kani_wayland::InputRegion::Empty)
        .unwrap();
    let _ = loop_.take_actions();
    assert_eq!(loop_.state().hit_test_input(10.0, 5.0), None);

    // Touch down/frame/cancel.
    loop_.push_event(CompositorEvent::Touch(TouchEvent::Down {
        id: 1,
        target: FocusTarget::Surface(panel),
        x: 100.0,
        y: 20.0,
        time: 20,
        serial: 5,
    }));
    loop_.push_event(CompositorEvent::Touch(TouchEvent::Frame { time: 21 }));
    let actions = loop_.process_pending();
    assert!(actions.iter().any(|a| matches!(a, Action::TouchFrame(f) if f.active.len() == 1 && f.sequence == 1)));
    assert_eq!(loop_.state().touch().point_count(), 1);
    loop_.push_event(CompositorEvent::Touch(TouchEvent::Cancel));
    loop_.push_event(CompositorEvent::Touch(TouchEvent::Frame { time: 22 }));
    let _ = loop_.process_pending();
    assert_eq!(loop_.state().touch().point_count(), 0);
    assert!(loop_.state().last_touch_frame().unwrap().cancelled);

    // Protocol gesture state machine.
    loop_.push_event(CompositorEvent::Gesture(GestureEvent::SwipeBegin {
        time: 30,
        fingers: 3,
        target: FocusTarget::Surface(panel),
    }));
    loop_.push_event(CompositorEvent::Gesture(GestureEvent::SwipeUpdate {
        time: 31,
        delta: (12.0, -3.0),
    }));
    let _ = loop_.process_pending();
    assert_eq!(loop_.state().gestures().active_kind(), Some(GestureKind::Swipe));
    assert_eq!(loop_.state().gestures().active().unwrap().translation, (12.0, -3.0));
    loop_.push_event(CompositorEvent::Gesture(GestureEvent::SwipeEnd {
        time: 32,
        cancelled: false,
    }));
    let _ = loop_.process_pending();
    assert!(loop_.state().gestures().active().is_none());
    assert_eq!(loop_.state().gestures().history().len(), 1);
}

#[test]
fn state_text_input_and_input_method_actions() {
    let mut loop_ = EventLoop::new();
    let panel = loop_.create_surface(panel_spec()).unwrap();
    let _ = loop_.take_actions();

    loop_.state_mut().enable_text_input(panel);
    let actions = loop_.take_actions();
    assert!(actions.contains(&Action::TextInputRequest(TextInputRequest::Enable)));
    assert!(actions.contains(&Action::TextInputRequest(TextInputRequest::Commit)));

    loop_.state_mut().set_text_input_cursor_rectangle(kani_wayland::Rect::new(4, 8, 120, 24));
    let actions = loop_.take_actions();
    assert!(actions.contains(&Action::TextInputRequest(
        TextInputRequest::SetCursorRectangle(kani_wayland::Rect::new(4, 8, 120, 24))
    )));

    loop_.push_event(CompositorEvent::TextInput(TextInputEvent::Enter { surface: panel }));
    loop_.push_event(CompositorEvent::TextInput(TextInputEvent::Preedit {
        text: "ni".into(),
        cursor_begin: 2,
        cursor_end: 2,
    }));
    loop_.push_event(CompositorEvent::TextInput(TextInputEvent::Done { serial: 1 }));
    let actions = loop_.process_pending();
    let edit = actions
        .iter()
        .find_map(|a| match a {
            Action::TextInputEdit(edit) => Some(edit),
            _ => None,
        })
        .expect("text input edit");
    assert_eq!(edit.preedit, Some(Preedit::new("ni", 2, 2)));
    assert_eq!(loop_.state().text_input().preedit().unwrap().text, "ni");
    assert_eq!(
        loop_.state().last_text_input_edit().unwrap().serial,
        1
    );

    loop_.push_event(CompositorEvent::TextInput(TextInputEvent::Commit {
        text: "你".into(),
    }));
    loop_.push_event(CompositorEvent::TextInput(TextInputEvent::Done { serial: 2 }));
    let _ = loop_.process_pending();
    assert_eq!(loop_.state().text_input().committed_text(), &["你".to_string()]);
    assert!(loop_.state().text_input().preedit().is_none());

    loop_.push_event(CompositorEvent::InputMethod(
        kani_wayland::InputMethodEvent::Activate,
    ));
    loop_.push_event(CompositorEvent::InputMethod(
        kani_wayland::InputMethodEvent::Done { serial: 9 },
    ));
    let _ = loop_.process_pending();
    assert!(loop_.state().input_method().is_active());
    loop_.state_mut().commit_text_input();
    let _ = loop_.take_actions();
    loop_.state_mut().disable_text_input();
    let actions = loop_.take_actions();
    assert!(actions.contains(&Action::TextInputRequest(TextInputRequest::Disable)));
}

#[test]
fn state_clipboard_offers_selection_receive_history_and_dnd() {
    let mut loop_ = EventLoop::new();
    let offer = OfferId(7);
    loop_.push_events([
        CompositorEvent::Clipboard(ClipboardEvent::Offer { offer }),
        CompositorEvent::Clipboard(ClipboardEvent::OfferMime {
            offer,
            mime: MIME_TEXT.into(),
        }),
        CompositorEvent::Clipboard(ClipboardEvent::OfferMime {
            offer,
            mime: "image/png".into(),
        }),
    ]);
    let _ = loop_.process_pending();
    loop_.push_event(CompositorEvent::Clipboard(ClipboardEvent::Selection {
        selection: SelectionKind::Clipboard,
        offer: Some(offer),
    }));
    let actions = loop_.process_pending();
    assert!(actions.iter().any(|a| matches!(
        a,
        Action::ClipboardSelectionChanged {
            selection: SelectionKind::Clipboard,
            owner: SelectionOwner::Remote(id)
        } if *id == offer
    )));
    assert_eq!(
        loop_.state().clipboard().selection_owner(SelectionKind::Clipboard),
        SelectionOwner::Remote(offer)
    );

    let transfer = loop_
        .state_mut()
        .clipboard_mut()
        .receive(SelectionKind::Clipboard, MIME_TEXT)
        .unwrap();
    let _ = loop_.take_actions();
    loop_.state_mut().drain_clipboard_requests();
    loop_
        .state_mut()
        .clipboard_mut()
        .push_chunk(transfer, b"external")
        .unwrap();
    let content = loop_
        .state_mut()
        .clipboard_mut()
        .finish_transfer(transfer)
        .unwrap();
    assert_eq!(content.text().as_deref(), Some("external"));
    assert_eq!(
        loop_
            .state()
            .clipboard()
            .paste_text(SelectionKind::Clipboard)
            .as_deref(),
        Some("external")
    );
    assert_eq!(loop_.state().clipboard().history().len(), 1);

    // Local copy takes ownership and updates bounded history.
    loop_.state_mut().clipboard_mut().set_max_history(2);
    loop_.state_mut().copy_to_clipboard("one", 10).unwrap();
    loop_.state_mut().copy_to_clipboard("two", 11).unwrap();
    let actions = loop_.take_actions();
    assert!(actions.iter().any(|a| matches!(
        a,
        Action::ClipboardRequest(ClipboardRequest::OfferSelection {
            selection: SelectionKind::Clipboard,
            ..
        })
    )));
    assert_eq!(
        loop_.state().clipboard().selection_owner(SelectionKind::Clipboard),
        SelectionOwner::Local
    );
    assert_eq!(loop_.state().clipboard().history().len(), 2);
    assert_eq!(
        loop_.state().clipboard().history()[0].content.text().as_deref(),
        Some("one")
    );
    assert_eq!(
        loop_.state().clipboard().history()[1].content.text().as_deref(),
        Some("two")
    );

    // Primary selection is independent.
    loop_.state_mut().set_primary_selection("primary", 12).unwrap();
    let _ = loop_.take_actions();
    assert_eq!(
        loop_.state().clipboard().paste_text(SelectionKind::Primary).as_deref(),
        Some("primary")
    );
    assert_eq!(
        loop_.state().clipboard().selection_owner(SelectionKind::Primary),
        SelectionOwner::Local
    );

    // Drag-and-drop basics through the state event loop.
    let dnd_offer = OfferId(8);
    loop_.push_events([
        CompositorEvent::Clipboard(ClipboardEvent::Offer { offer: dnd_offer }),
        CompositorEvent::Clipboard(ClipboardEvent::OfferMime {
            offer: dnd_offer,
            mime: MIME_TEXT.into(),
        }),
        CompositorEvent::Clipboard(ClipboardEvent::OfferSourceActions {
            offer: dnd_offer,
            actions: DndAction::COPY | DndAction::MOVE,
        }),
        CompositorEvent::Clipboard(ClipboardEvent::DndEnter {
            offer: dnd_offer,
            surface: SurfaceId(1),
            x: 50.0,
            y: 60.0,
            serial: 77,
        }),
    ]);
    let _ = loop_.process_pending();
    loop_
        .state_mut()
        .clipboard_mut()
        .accept_dnd(MIME_TEXT, DndAction::COPY)
        .unwrap();
    let _ = loop_.take_actions();
    loop_.state_mut().drain_clipboard_requests();
    loop_.push_event(CompositorEvent::Clipboard(ClipboardEvent::DndDrop));
    let _ = loop_.process_pending();
    let drop_transfer = loop_.state_mut().clipboard_mut().receive_drop().unwrap();
    let _ = loop_.take_actions();
    loop_.state_mut().drain_clipboard_requests();
    loop_
        .state_mut()
        .clipboard_mut()
        .push_chunk(drop_transfer, b"drop")
        .unwrap();
    let drop_content = loop_
        .state_mut()
        .clipboard_mut()
        .finish_transfer(drop_transfer)
        .unwrap();
    assert_eq!(drop_content.text().as_deref(), Some("drop"));
    loop_
        .state_mut()
        .clipboard_mut()
        .finish_dnd(DndAction::COPY)
        .unwrap();
    assert!(!loop_.state().clipboard().dnd().active);
}

#[test]
fn pointer_event_types_are_public_and_usable_directly() {
    use kani_wayland::{PointerEvent, PointerState};
    let mut pointer = PointerState::new();
    let target = FocusTarget::Surface(SurfaceId(42));
    pointer.handle_event(PointerEvent::Enter {
        target,
        x: 0.0,
        y: 0.0,
    });
    pointer.handle_event(PointerEvent::Button {
        time: 1,
        button: kani_wayland::BTN_LEFT,
        state: KeyState::Pressed,
        serial: 1,
    });
    let frame = pointer.handle_event(PointerEvent::Frame).unwrap();
    assert_eq!(frame.buttons, vec![kani_wayland::BTN_LEFT]);
}
