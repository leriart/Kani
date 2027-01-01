use kani_wayland::protocols::*;
use kani_wayland::{
    BackgroundEffectCapabilities, ClipboardEvent, ClipboardRequest, CompositorEvent, EventLoop,
    InputRegion, MIME_TEXT, OfferId, Rect, SelectionKind, SessionProtocolAction, SurfaceId,
    WindowSpec, WorkspaceState,
};

#[test]
fn session_protocols_aggregate_and_drain_actions() {
    let mut protocols = SessionProtocols::new();
    protocols.lock.lock(7).unwrap();
    protocols
        .lock
        .create_surface(LockSurfaceSpec::new(Some("DP-1".into()), 1920, 1080))
        .unwrap();
    let capture = protocols
        .capture
        .capture_output(CaptureProtocol::WlrScreencopy, "DP-1", false, false);
    protocols.idle_inhibit.create(Some(SurfaceId(1)), Some("video".into()));
    protocols.idle_monitor.create_notification(None, 1000);
    protocols
        .shortcut_inhibit
        .inhibit(None, SurfaceId(2))
        .unwrap();
    protocols
        .background_effect
        .set_capabilities(BackgroundEffectCapabilities { blur: true });
    let effect = protocols.background_effect.create_effect(SurfaceId(3));
    protocols
        .background_effect
        .set_blur_region(effect, Some(InputRegion::Full))
        .unwrap();
    protocols
        .global_shortcuts
        .bind("toggle", "Toggle", "SUPER+T", None)
        .unwrap();

    let snapshot = protocols.actions();
    assert!(snapshot.iter().any(|a| matches!(a, SessionProtocolAction::Lock(LockAction::Lock { serial: 7 }))));
    assert!(snapshot
        .iter()
        .any(|a| matches!(a, SessionProtocolAction::Capture(CaptureAction::CreateFrame { request, .. }) if *request == capture)));
    assert!(snapshot
        .iter()
        .any(|a| matches!(a, SessionProtocolAction::IdleInhibit(_))));
    assert!(snapshot
        .iter()
        .any(|a| matches!(a, SessionProtocolAction::IdleMonitor(_))));
    assert!(snapshot
        .iter()
        .any(|a| matches!(a, SessionProtocolAction::ShortcutInhibit(_))));
    assert!(snapshot
        .iter()
        .any(|a| matches!(a, SessionProtocolAction::BackgroundEffect(_))));
    assert!(snapshot
        .iter()
        .any(|a| matches!(a, SessionProtocolAction::GlobalShortcut(_))));

    let drained = protocols.take_actions();
    assert_eq!(drained.len(), snapshot.len());
    assert!(protocols.actions().is_empty());
    assert!(protocols.take_actions().is_empty());
    assert_eq!(protocols.background_effect.effects_count(), 1);
    assert!(protocols.background_effect.effect_for_surface(SurfaceId(3)).is_some());
    assert!(protocols.is_security_active());
}

#[test]
fn workspace_state_and_client_protocol_action_surface_compile_headless() {
    // Constructing/using pure state never touches a Wayland session.
    let state = WorkspaceState::default();
    assert!(state.workspace(1).is_none());
    assert!(state.group(1).is_none());

    // Compile-time check of the live client action API surface (never called
    // without an explicit WaylandClient::connect in a live session).
    #[allow(dead_code)]
    fn api_surface(client: &mut kani_wayland::WaylandClient) {
        let _ = client.capabilities();
        let _ = client.copy_text("hello");
        let _ = client.set_primary_selection("primary");
        let _ = client.receive_clipboard(SelectionKind::Clipboard, &[MIME_TEXT]);
        let _ = client.pump_clipboard_transfers();
        let _ = client.enable_text_input(SurfaceId(1));
        let _ = client.text_input();
        let _ = client.input_method();
        let _ = client.lock_session();
        let _ = client.create_lock_surface(LockSurfaceSpec::new(
            Some("DP-1".into()),
            1024,
            768,
        ));
        let _ = client.unlock_session();
        let _ = client.create_idle_inhibitor(Some(SurfaceId(1)), Some("test".into()));
        let _ = client.create_idle_monitor(None, 1000);
        let _ = client.inhibit_shortcuts(None, SurfaceId(1));
        let _ = client.create_background_effect(SurfaceId(1));
        let _ = client.set_background_blur_region(
            BackgroundEffectId(1),
            Some(InputRegion::from_rects([Rect::new(0, 0, 10, 10)])),
        );
        let _ = client.capture_output(CaptureProtocol::WlrScreencopy, "DP-1", false, false);
        let _ = client.capture_toplevel(CaptureProtocol::ExtImageCopy, "0x1", false);
        let _ = client.destroy_capture(CaptureId(1));
        let _ = client.bind_global_shortcut("name", "desc", "SUPER+X", None);
        let _ = client.workspaces();
        let _ = client.session_protocols();
        let _ = client.take_capture_notifications();
        let _ = client.clear_clipboard_history();
    }
}

#[test]
fn clipboard_action_requests_are_emitted_by_headless_state() {
    let mut loop_ = EventLoop::new();
    loop_
        .state_mut()
        .copy_to_clipboard("copied", 1)
        .unwrap();
    let actions = loop_.take_actions();
    assert!(actions.iter().any(|a| matches!(
        a,
        kani_wayland::Action::ClipboardRequest(ClipboardRequest::OfferSelection {
            selection: SelectionKind::Clipboard,
            mime_types,
        }) if mime_types.iter().any(|mime| mime == MIME_TEXT)
    )));
    loop_
        .state_mut()
        .set_primary_selection("primary", 2)
        .unwrap();
    let actions = loop_.take_actions();
    assert!(actions.iter().any(|a| matches!(
        a,
        kani_wayland::Action::ClipboardRequest(ClipboardRequest::OfferSelection {
            selection: SelectionKind::Primary,
            ..
        })
    )));
    let offer = OfferId(9);
    loop_.push_event(CompositorEvent::Clipboard(ClipboardEvent::Offer { offer }));
    loop_.push_event(CompositorEvent::Clipboard(ClipboardEvent::OfferMime {
        offer,
        mime: MIME_TEXT.into(),
    }));
    loop_.push_event(CompositorEvent::Clipboard(ClipboardEvent::Selection {
        selection: SelectionKind::Clipboard,
        offer: Some(offer),
    }));
    let actions = loop_.process_pending();
    assert!(actions.iter().any(|a| matches!(
        a,
        kani_wayland::Action::ClipboardSelectionChanged {
            selection: SelectionKind::Clipboard,
            owner: kani_wayland::SelectionOwner::Remote(id),
        } if *id == offer
    )));
    let _ = WindowSpec::for_namespace("panel");
}
