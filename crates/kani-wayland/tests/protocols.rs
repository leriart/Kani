use kani_wayland::protocols::*;
use kani_wayland::{
    BackgroundEffectCapabilities, InputRegion, KeyboardInteractivity, Rect, SurfaceId,
};

#[test]
fn session_lock_lifecycle_requires_configured_surfaces_and_serial() {
    let mut lock = SessionLockState::new();
    assert_eq!(lock.phase(), SessionLockPhase::Unlocked);
    assert!(lock.create_surface(LockSurfaceSpec::new(Some("DP-1".into()), 1920, 1080)).is_err());

    lock.lock(42).unwrap();
    assert_eq!(lock.phase(), SessionLockPhase::Locking);
    assert_eq!(lock.take_actions(), vec![LockAction::Lock { serial: 42 }]);

    let dp1 = lock
        .create_surface(LockSurfaceSpec::new(Some("DP-1".into()), 1920, 1080))
        .unwrap();
    // Duplicate output is rejected while locking.
    assert_eq!(
        lock.create_surface(LockSurfaceSpec::new(Some("DP-1".into()), 1920, 1080)),
        Err(LockError::DuplicateOutput("DP-1".into()))
    );
    let hdmi = lock
        .create_surface(LockSurfaceSpec::new(Some("HDMI-A-1".into()), 2560, 1440))
        .unwrap();
    let _ = lock.take_actions();

    lock.configure(dp1, 1, 1920, 1080).unwrap();
    lock.configure(hdmi, 2, 2560, 1440).unwrap();
    // Not all surfaces committed yet.
    assert!(!lock.all_surfaces_ready());
    assert_eq!(lock.locked(42), Err(LockError::NotLocking));
    lock.commit(dp1).unwrap();
    lock.commit(hdmi).unwrap();
    assert!(lock.all_surfaces_ready());
    let actions = lock.take_actions();
    assert!(actions.contains(&LockAction::AckConfigure { surface: dp1, serial: 1 }));
    assert!(actions.contains(&LockAction::CommitSurface { surface: hdmi }));
    assert_eq!(lock.surface(dp1).unwrap().logical_size, (1920, 1080));
    assert_eq!(lock.surface(dp1).unwrap().spec.keyboard_interactivity, KeyboardInteractivity::Exclusive);

    // Wrong serial is rejected; correct serial locks and maps all surfaces.
    assert_eq!(
        lock.locked(7),
        Err(LockError::SerialMismatch {
            expected: 42,
            got: 7
        })
    );
    lock.locked(42).unwrap();
    assert_eq!(lock.phase(), SessionLockPhase::Locked);
    assert!(lock.phase().is_locked());
    assert!(lock.surfaces().all(|surface| surface.mapped));

    // Lock surface window spec converts to an overlay layer-shell contract.
    let spec = lock.surface(dp1).unwrap().spec.to_window_spec();
    assert_eq!(spec.layer, kani_wayland::Layer::Overlay);
    assert_eq!(spec.anchors, kani_wayland::Anchors::ALL);
    assert!(spec.keyboard_interactivity.accepts_keyboard_focus());

    lock.unlock_and_destroy().unwrap();
    assert_eq!(lock.phase(), SessionLockPhase::Finished);
    assert!(lock.take_actions().contains(&LockAction::UnlockAndDestroy));
    assert!(lock.surfaces().next().is_none());

    // A compositor-initiated finish resets the state too.
    lock.lock(50).unwrap();
    lock.finished();
    assert_eq!(lock.phase(), SessionLockPhase::Finished);
}

#[test]
fn wlr_screencopy_and_ext_image_copy_frame_states() {
    let mut capture = CaptureState::new();
    let wlr = capture.capture_output(CaptureProtocol::WlrScreencopy, "DP-1", true, true);
    assert_eq!(
        capture.take_actions(),
        vec![CaptureAction::CreateFrame {
            request: wlr,
            protocol: CaptureProtocol::WlrScreencopy
        }]
    );
    assert_eq!(capture.request(wlr).unwrap().phase, CapturePhase::Pending);

    // wlr-screencopy buffer event then ready.
    capture
        .handle_event(CaptureEvent::Buffer {
            request: wlr,
            width: 1920,
            height: 1080,
            stride: 1920 * 4,
            format: 0,
        })
        .unwrap();
    let req = capture.request(wlr).unwrap();
    assert_eq!(req.phase, CapturePhase::BufferAttached);
    assert_eq!(req.target.output_name(), Some("DP-1"));
    assert_eq!(req.frame.as_ref().unwrap().width, 1920);
    capture
        .handle_event(CaptureEvent::Damage {
            request: wlr,
            x: 0,
            y: 0,
            width: 100,
            height: 50,
            timestamp_mhz: 10,
        })
        .unwrap();
    capture
        .handle_event(CaptureEvent::Ready {
            request: wlr,
            timestamp_mhz: 20,
        })
        .unwrap();
    let actions = capture.take_actions();
    assert!(actions.contains(&CaptureAction::FrameCompleted {
        request: wlr,
        width: 1920,
        height: 1080,
        timestamp_mhz: 20,
    }));
    assert_eq!(capture.request(wlr).unwrap().phase, CapturePhase::FrameReady);
    assert_eq!(capture.request(wlr).unwrap().damages.len(), 1);
    assert_eq!(capture.frames_completed(), 1);
    capture.destroy_request(wlr).unwrap();
    assert_eq!(capture.request(wlr).unwrap().phase, CapturePhase::Done);

    // ext-image-copy: frame metadata, attach buffer, ready.
    let ext = capture.capture_region(
        CaptureProtocol::ExtImageCopy,
        "HDMI-A-1",
        10,
        20,
        640,
        480,
        false,
        false,
    );
    let _ = capture.take_actions();
    capture
        .handle_event(CaptureEvent::Frame {
            request: ext,
            width: 640,
            height: 480,
            format: 1,
            transform: 0,
            timestamp_mhz: 100,
        })
        .unwrap();
    assert_eq!(capture.request(ext).unwrap().phase, CapturePhase::FrameAvailable);
    capture.attach_buffer(ext, 640, 480, 640 * 4, 1).unwrap();
    assert!(capture
        .take_actions()
        .contains(&CaptureAction::CopyBuffer {
            request: ext,
            buffer: CaptureBufferInfo {
                width: 640,
                height: 480,
                stride: 640 * 4,
                format: 1
            }
        }));
    // Damage rejected when not requested.
    assert!(capture
        .handle_event(CaptureEvent::Damage {
            request: ext,
            x: 0,
            y: 0,
            width: 1,
            height: 1,
            timestamp_mhz: 5
        })
        .is_err());
    capture
        .handle_event(CaptureEvent::Ready {
            request: ext,
            timestamp_mhz: 101,
        })
        .unwrap();
    assert_eq!(capture.frames_completed(), 2);

    // Failed toplevel capture transitions terminal.
    let failed = capture.capture_toplevel(CaptureProtocol::ExtImageCopy, "0xabc", true);
    let _ = capture.take_actions();
    capture
        .handle_event(CaptureEvent::Failed {
            request: failed,
            reason: "toplevel gone".into(),
        })
        .unwrap();
    assert!(matches!(
        capture.request(failed).unwrap().phase,
        CapturePhase::Failed(_)
    ));
    assert_eq!(capture.frames_failed(), 1);
    assert!(capture.attach_buffer(failed, 10, 10, 40, 0).is_err());
}

#[test]
fn idle_inhibit_and_idle_monitor_models() {
    let mut inhibit = IdleInhibitState::new();
    assert!(!inhibit.is_inhibited());
    let surface = SurfaceId(3);
    let idler = inhibit.create(Some(surface), Some("video".into()));
    assert!(inhibit.is_inhibited());
    assert!(inhibit.take_actions().iter().any(|a| matches!(
        a,
        IdleInhibitAction::CreateInhibitor { id, surface: Some(_) } if *id == idler
    )));
    inhibit.set_active(idler, false);
    assert!(!inhibit.is_inhibited());
    inhibit.set_active(idler, true);
    inhibit.surface_destroyed(surface);
    assert!(!inhibit.is_inhibited());
    assert!(!inhibit.destroy(idler));

    let mut monitor = IdleMonitorState::new();
    let notification = monitor.create_notification(Some("seat0".into()), 60_000);
    assert_eq!(monitor.notification(notification).unwrap().phase, IdlePhase::Waiting);
    assert!(monitor.idled(notification));
    assert!(monitor.is_idle());
    assert!(monitor.resumed(notification));
    assert_eq!(monitor.notification(notification).unwrap().phase, IdlePhase::Resumed);
    monitor.notify_activity();
    assert_eq!(monitor.activity_count(), 1);
    assert_eq!(monitor.notification(notification).unwrap().phase, IdlePhase::Waiting);
    assert!(!monitor.is_idle());
    assert!(monitor.destroy_notification(notification));
    assert!(monitor.notification(notification).is_none());
}

#[test]
fn shortcut_inhibit_and_background_effect_states() {
    let mut shortcuts = ShortcutInhibitState::new();
    let surface = SurfaceId(7);
    let inhibitor = shortcuts.inhibit(Some("seat0".into()), surface).unwrap();
    assert!(shortcuts
        .inhibit(Some("seat0".into()), surface)
        .is_err());
    assert!(!shortcuts.surface_inhibited(surface));
    shortcuts.active(inhibitor).unwrap();
    assert!(shortcuts.surface_inhibited(surface));
    shortcuts.inactive(inhibitor).unwrap();
    assert!(!shortcuts.surface_inhibited(surface));
    shortcuts.active(inhibitor).unwrap();
    shortcuts.surface_destroyed(surface);
    assert!(shortcuts.inhibitor(inhibitor).is_none());
    assert!(!shortcuts.surface_inhibited(surface));

    let mut effects = BackgroundEffectState::new();
    let effect = effects.create_effect(surface);
    // Blur region requires the capability.
    assert!(effects.set_blur_region(effect, Some(InputRegion::Full)).is_err());
    effects.set_capabilities(BackgroundEffectCapabilities { blur: true });
    let region = InputRegion::from_rects([Rect::new(0, 0, 100, 40)]);
    effects.set_blur_region(effect, Some(region.clone())).unwrap();
    assert_eq!(
        effects.effect(effect).unwrap().blur_region,
        Some(region.clone())
    );
    assert_eq!(
        effects.effect_for_surface(surface).unwrap().blur_region,
        Some(region)
    );
    assert!(effects.take_actions().iter().any(|a| matches!(
        a,
        BackgroundEffectAction::SetBlurRegion { id, .. } if *id == effect
    )));
    effects.surface_destroyed(surface);
    assert!(effects.effect(effect).is_none());
}

#[test]
fn screen_corner_overlays_and_global_shortcuts() {
    let mut corners = ScreenCornerState::standard(Some("DP-1"), (24, 24), 8, true);
    assert_eq!(corners.specs().count(), 4);
    let specs = corners.window_specs();
    assert_eq!(specs.len(), 4);
    assert!(specs
        .iter()
        .all(|spec| spec.layer == kani_wayland::Layer::Overlay && spec.namespace.starts_with("corner-")));
    let top_left = corners.get(ScreenCorner::TopLeft).unwrap();
    assert_eq!(top_left.placement((1920, 1080)), Rect::new(0, 0, 24, 24));
    let bottom_right = corners.get(ScreenCorner::BottomRight).unwrap();
    assert_eq!(bottom_right.placement((1920, 1080)), Rect::new(1896, 1056, 24, 24));
    assert_eq!(top_left.input_region(), InputRegion::Empty);

    // Interactive corner gets a rounded hit mask.
    corners.set(ScreenCornerSpec::new(ScreenCorner::TopRight, 48, 48, 12).with_click_through(false));
    let top_right = corners.get(ScreenCorner::TopRight).unwrap();
    assert!(top_right.input_region().contains(24, 24));
    assert!(!top_right.input_region().contains(0, 0));
    assert_eq!(top_right.placement((1920, 1080)), Rect::new(1872, 0, 48, 48));

    let mut shortcuts = GlobalShortcutsState::new();
    let id = shortcuts
        .bind("menu", "Open menu", "SUPER+Space", Some(SurfaceId(1)))
        .unwrap();
    assert!(shortcuts
        .bind("menu", "dup", "ALT+X", None)
        .is_err());
    shortcuts.bound(id).unwrap();
    assert_eq!(
        shortcuts.shortcut_by_name("menu").unwrap().phase,
        GlobalShortcutPhase::Bound
    );
    shortcuts.pressed(id, 100).unwrap();
    assert!(shortcuts.shortcut(id).unwrap().pressed);
    shortcuts.released(id, 120).unwrap();
    shortcuts.activated(id).unwrap();
    let signals = shortcuts.take_signals();
    assert!(signals.iter().any(|s| matches!(
        s,
        GlobalShortcutSignal::Pressed { id: signal_id, timestamp_ms: 100, .. } if *signal_id == id
    )));
    assert!(signals.iter().any(|s| matches!(s, GlobalShortcutSignal::Activated { .. })));
    shortcuts.denied(id, Some("reserved".into())).unwrap();
    assert_eq!(shortcuts.shortcut(id).unwrap().phase, GlobalShortcutPhase::Denied);
    shortcuts.revoked(id).unwrap();
    assert_eq!(shortcuts.shortcut(id).unwrap().phase, GlobalShortcutPhase::Revoked);
    assert_eq!(shortcuts.unbind(id), Ok(()));
    assert!(shortcuts.unbind(id).is_err());
}

#[test]
fn window_resize_configure_clamping_and_actions() {
    let surface = SurfaceId(4);
    let mut window = WindowControlState::new(surface);
    window.set_min_size(200, 150).unwrap();
    window.set_max_size(800, 600).unwrap();
    assert!(window.set_min_size(900, 0).is_err());
    assert!(window.set_max_size(100, 100).is_err());

    let edge = ResizeEdge::TOP_LEFT;
    assert_eq!(edge.bits(), 5);
    let action = window.request_resize(Some("seat0".into()), 11, edge).unwrap();
    assert_eq!(
        action,
        WindowControlAction::Resize {
            surface,
            seat: Some("seat0".into()),
            serial: 11,
            edge
        }
    );
    assert_eq!(
        window.request_resize(None, 0, edge),
        Err(WindowControlError::ZeroSerial)
    );
    assert_eq!(
        window.request_resize(None, 1, ResizeEdge::NONE),
        Err(WindowControlError::EmptyResizeEdge)
    );
    let move_action = window.request_move(None, 12).unwrap();
    assert!(matches!(move_action, WindowControlAction::Move { serial: 12, .. }));

    // Configure clamps to min/max and bounds, tracks states.
    let mut configure = ToplevelConfigure {
        width: 100,
        height: 900,
        states: vec![ToplevelState::Maximized, ToplevelState::TiledLeft],
        bounds: Some((1000, 500)),
    };
    window.apply_configure(configure.clone());
    configure.width = 200; // min width
    configure.height = 500; // bounded height
    assert_eq!(window.configure.width, 200);
    assert_eq!(window.configure.height, 500);
    assert!(window.configure.is_maximized());
    assert!(window.configure.is_tiled());
    window.set_fullscreen(true);
    assert!(window.configure.is_fullscreen());
    window.set_maximized(false);
    assert!(!window.configure.is_maximized());
    let ack = window.ack_configure(21).unwrap();
    assert_eq!(ack, WindowControlAction::AckConfigure { surface, serial: 21 });
    assert_eq!(window.last_serial, Some(21));
    let close = window.request_close();
    assert_eq!(close, WindowControlAction::Close { surface });
    assert!(window.close_requested);
}

#[test]
fn aggregate_session_protocols_contract() {
    let mut protocols = SessionProtocols::new();
    protocols.lock.lock(1).unwrap();
    protocols
        .lock
        .create_surface(LockSurfaceSpec::new(Some("DP-1".into()), 1920, 1080))
        .unwrap();
    protocols.capture.capture_output(CaptureProtocol::WlrScreencopy, "DP-1", false, false);
    protocols.install_screen_corners(Some("DP-1"), (20, 20), 6);
    let effect = protocols.background_effect.create_effect(SurfaceId(1));
    protocols
        .background_effect
        .set_capabilities(BackgroundEffectCapabilities { blur: true });
    protocols.set_blur_region(effect, Some(InputRegion::Full)).unwrap();
    let window = protocols.window_mut(SurfaceId(1));
    window.set_maximized(true);
    assert!(protocols.screen_corners.specs().count() == 4);
    assert_eq!(protocols.capture_outputs_for_test(), vec!["DP-1".to_string()]);
    assert!(protocols.is_security_active());

    // Input region mask helpers.
    let region = InputRegion::rounded_rect(80, 30, 8);
    assert!(!region.is_empty());
    let full = InputRegion::Full;
    assert_eq!(full.union(&region), InputRegion::Full);
    assert!(full.is_full(80, 30));
    assert!(InputRegion::Empty.is_full(0, 10));
    assert!(!region.contains_rect(Rect::new(-10, -10, 5, 5)));
    assert!(region.contains_rect(Rect::new(30, 10, 10, 10)));
}

trait CaptureOutputsTestExt {
    fn capture_outputs_for_test(&self) -> Vec<String>;
}

impl CaptureOutputsTestExt for SessionProtocols {
    fn capture_outputs_for_test(&self) -> Vec<String> {
        let mut outputs: Vec<String> = self
            .capture
            .requests()
            .filter_map(|r| r.target.output_name().map(str::to_string))
            .collect();
        outputs.sort();
        outputs.dedup();
        outputs
    }
}
