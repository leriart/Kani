//! Headless tests for the live input-method / capture-source / lock-content
//! wiring added on top of the raw protocol clients. No Wayland connection is
//! opened; synthetic wire events drive the same state machines the live
//! dispatch uses.

use kani_wayland::protocols::{
    CaptureError, CaptureEvent, CaptureId, CaptureProtocol, CaptureState, CaptureTarget,
    LockSurfaceContent, LockSurfaceSpec, SessionLockState,
};
use kani_wayland::{
    ContentType, InputMethodEvent, InputMethodRequest, InputMethodState, SurroundingText,
    TextChangeCause,
};

#[test]
fn input_method_done_serial_is_wire_done_count() {
    // zwp_input_method_v2.done has no serial argument; passing 0 (raw wire)
    // must yield the running done count as the commit serial.
    let mut im = InputMethodState::new();
    im.handle_event(InputMethodEvent::Activate);
    im.handle_event(InputMethodEvent::Done { serial: 0 });
    assert_eq!(im.done_count(), 1);
    assert_eq!(im.last_done_serial(), Some(1));
    assert_eq!(im.commit(), Some(1));
    im.handle_event(InputMethodEvent::Done { serial: 0 });
    im.handle_event(InputMethodEvent::Done { serial: 0 });
    assert_eq!(im.done_count(), 3);
    assert_eq!(im.commit(), Some(3));
    let requests = im.take_requests();
    assert!(requests.contains(&InputMethodRequest::Commit { serial: 1 }));
    assert!(requests.contains(&InputMethodRequest::Commit { serial: 3 }));
}

#[test]
fn input_method_explicit_serial_still_counts_dones() {
    // Synthetic callers passing an explicit serial keep it, while the count
    // still advances for diagnostics.
    let mut im = InputMethodState::new();
    im.handle_event(InputMethodEvent::Activate);
    im.handle_event(InputMethodEvent::Done { serial: 42 });
    assert_eq!(im.done_count(), 1);
    assert_eq!(im.last_done_serial(), Some(42));
    assert_eq!(im.commit(), Some(42));
}

#[test]
fn input_method_grab_and_popup_requests_carry_state() {
    let mut im = InputMethodState::new();
    im.handle_event(InputMethodEvent::Activate);
    im.handle_event(InputMethodEvent::SurroundingText(SurroundingText::new(
        "hello", 5, 5,
    )));
    im.handle_event(InputMethodEvent::TextChangeCause(TextChangeCause::Other));
    im.handle_event(InputMethodEvent::ContentType(ContentType::new(0, 5)));
    im.set_popup_surface(Some(kani_wayland::SurfaceId(7)));
    assert!(im.grab_keyboard());
    im.set_keyboard_grabbed(true);
    assert!(im.keyboard_grabbed());
    assert!(im.get_input_popup_surface());
    let requests = im.take_requests();
    assert!(requests.contains(&InputMethodRequest::GrabKeyboard));
    assert!(
        requests.contains(&InputMethodRequest::GetInputPopupSurface {
            surface: Some(kani_wayland::SurfaceId(7))
        })
    );
    // Deactivate releases the grab in the model.
    im.handle_event(InputMethodEvent::Deactivate);
    assert!(!im.keyboard_grabbed());
    assert!(!im.is_active());
}

#[test]
fn capture_source_target_roundtrip_and_failure_cleanup() {
    let mut capture = CaptureState::new();
    let id = capture.capture_source(12, false);
    assert_eq!(
        capture.request(id).map(|r| &r.target),
        Some(&CaptureTarget::Source { handle: 12 })
    );
    assert_eq!(
        capture.request(id).unwrap().protocol,
        CaptureProtocol::ExtImageCopy
    );
    // Frame metadata + buffer + ready completes the session.
    capture
        .handle_event(CaptureEvent::Frame {
            request: id,
            width: 800,
            height: 600,
            format: 1,
            transform: 0,
            timestamp_mhz: 0,
        })
        .unwrap();
    capture.attach_buffer(id, 800, 600, 3200, 1).unwrap();
    capture
        .handle_event(CaptureEvent::Ready {
            request: id,
            timestamp_mhz: 99,
        })
        .unwrap();
    assert_eq!(capture.frames_completed(), 1);
    // Destroy is idempotent on terminal frames and removes cleanly.
    capture.destroy_request(id).unwrap();
    assert!(capture.remove_request(id));
    assert!(capture.request(id).is_none());
    let _ = CaptureId(0);
}

#[test]
fn capture_unknown_source_handle_fails_explicitly() {
    // The live client fails Source captures whose handle has no proxy; the
    // model side must surface that as Failed, never as success.
    let mut capture = CaptureState::new();
    let id = capture.capture_source(999, false);
    capture
        .handle_event(CaptureEvent::Failed {
            request: id,
            reason: "foreign toplevel handle 999 not found".into(),
        })
        .unwrap();
    assert_eq!(capture.frames_failed(), 1);
    assert!(matches!(
        capture.request(id).map(|r| &r.phase),
        Some(kani_wayland::CapturePhase::Failed(_))
    ));
    // Invalid buffer sizes are rejected without touching the request.
    let id2 = capture.capture_source(5, false);
    assert_eq!(
        capture.attach_buffer(id2, 0, 10, 40, 1),
        Err(CaptureError::InvalidBufferSize)
    );
}

#[test]
fn lock_surface_content_stages_and_commits() {
    let mut lock = SessionLockState::new();
    lock.lock(3).unwrap();
    let id = lock
        .create_surface(LockSurfaceSpec::new(Some("DP-1".into()), 1920, 1080))
        .unwrap();
    let mut content = LockSurfaceContent::new(Some([10, 20, 30, 255]));
    content.push_rect(100, 100, 200, 50, [255, 0, 0, 255]);
    content.push_rect(0, 0, 0, 10, [0, 255, 0, 255]); // zero-width ignored
    lock.set_content(id, content).unwrap();
    let surface = lock.surface(id).unwrap();
    assert_eq!(surface.content.color, Some([10, 20, 30, 255]));
    assert_eq!(surface.content.rects.len(), 1);
    lock.configure(id, 9, 1920, 1080).unwrap();
    lock.commit(id).unwrap();
    lock.locked(3).unwrap();
    assert!(lock.phase().is_locked());
    assert!(lock.surface(id).unwrap().mapped);
    lock.unlock_and_destroy().unwrap();
    assert!(lock.surface(id).is_none());
}
