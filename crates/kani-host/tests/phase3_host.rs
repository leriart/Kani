// SPDX-License-Identifier: AGPL-3.0-only
use kani_host::HeadlessShell;
use kani_runtime::RuntimeConfig;
use kani_session::protocols::{LockSurfaceSpec, ScreenCornerState, SessionProtocols};
use kani_session::{ScreenInfo, SessionProtocolContract, WindowRole};
use kani_wayland::{CompositorEvent, SurfacePhase};

#[test]
fn headless_host_applies_lock_and_corner_protocol_contract() {
    let screens = vec![ScreenInfo::new("DP-1", 1920, 1080, 1.0).primary()];
    let mut host = HeadlessShell::new(RuntimeConfig::isolated(), screens.clone());
    host.session_mut().set_screens(screens);

    let mut protocols = SessionProtocols::new();
    protocols.lock.lock(9).unwrap();
    protocols
        .lock
        .create_surface(LockSurfaceSpec::new(Some("DP-1".into()), 1920, 1080))
        .unwrap();
    protocols.screen_corners = ScreenCornerState::standard(Some("DP-1"), (24, 24), 8, true);
    let contract = SessionProtocolContract::from_protocols(protocols);
    assert_eq!(contract.to_session_plan().len(), 5);

    let ids = host.apply_protocol_contract(contract).expect("protocol plan applies");
    assert_eq!(ids.len(), 5);
    assert_eq!(host.report().session_windows, 5);
    assert_eq!(host.protocol_contract().lock().surfaces().count(), 1);

    // Configure every protocol surface (layer-shell surfaces).
    let surfaces: Vec<(kani_wayland::SurfaceId, u32, u32)> = host
        .session()
        .windows()
        .filter_map(|record| {
            let surface = record.surface?;
            let (w, h) = record.spec.size.unwrap_or((0, 0));
            Some((surface, w, h))
        })
        .collect();
    for (surface, w, h) in surfaces {
        let _ = host.session_mut().inject_event(CompositorEvent::LayerConfigure {
            surface,
            serial: 1,
            width: w,
            height: h,
        });
    }
    assert!(host.session().windows().all(|record| {
        let surface = record.surface.unwrap();
        matches!(
            host.session().backend().state().surface(surface).unwrap().phase,
            SurfacePhase::Mapped
        )
    }));
    assert!(host
        .session()
        .windows()
        .any(|record| record.config.role == WindowRole::SessionLock));
    assert_eq!(
        host.session()
            .windows()
            .filter(|record| record.config.role == WindowRole::ScreenCorner)
            .count(),
        4
    );

    // Dirty scheduling: invalidate one window and present it.
    let window = *ids.first().unwrap();
    host.invalidate_window(window).unwrap();
    assert!(!host.session().dirty_windows().is_empty());
    host.tick_dirty(16.0);
    assert!(host.report().frames_presented >= 1);
}
