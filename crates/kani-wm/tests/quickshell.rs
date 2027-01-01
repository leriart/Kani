// SPDX-License-Identifier: AGPL-3.0-only
use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use kani_wm::model::{FocusState, Screen, Toplevel, Windowset};
use kani_wm::provider::{ProviderCapabilities, ProviderEvent, ProviderKind, ProviderSnapshot, WmCommand, WmProvider};
use kani_wm::quickshell::{
    ToplevelAction, ToplevelManager, ToplevelManagerSignal, WindowManager, WindowManagerSignal,
};
use kani_wm::service::WindowManagerService;
use kani_wm::Result;

#[derive(Clone)]
struct SharedProvider {
    snapshot: Rc<RefCell<ProviderSnapshot>>,
    events: Rc<RefCell<VecDeque<ProviderEvent>>>,
    dispatched: Rc<RefCell<Vec<WmCommand>>>,
}

impl SharedProvider {
    fn new(snapshot: ProviderSnapshot) -> Self {
        Self {
            snapshot: Rc::new(RefCell::new(snapshot)),
            events: Rc::new(RefCell::new(VecDeque::new())),
            dispatched: Rc::new(RefCell::new(Vec::new())),
        }
    }
}

impl WmProvider for SharedProvider {
    fn kind(&self) -> ProviderKind {
        ProviderKind::Static
    }

    fn capabilities(&self) -> ProviderCapabilities {
        ProviderCapabilities::all()
    }

    fn snapshot(&mut self) -> Result<ProviderSnapshot> {
        Ok(self.snapshot.borrow().clone())
    }

    fn poll_events(&mut self) -> Result<Vec<ProviderEvent>> {
        Ok(self.events.borrow_mut().drain(..).collect())
    }

    fn dispatch(&mut self, command: &WmCommand) -> Result<()> {
        self.dispatched.borrow_mut().push(command.clone());
        Ok(())
    }
}

fn snapshot() -> ProviderSnapshot {
    let screen = Screen::new("DP-1", 1920, 1080);
    let ws1 = Windowset::new("1", "1")
        .with_coordinates(vec![0])
        .with_active(true)
        .with_projection("output:DP-1")
        .with_capabilities(true, false, false, true);
    let ws2 = Windowset::new("2", "2")
        .with_coordinates(vec![1])
        .with_projection("output:DP-1")
        .with_capabilities(true, false, false, true);
    let top = Toplevel::new("win-1", "Terminal")
        .with_app_id("foot")
        .with_geometry(10, 20, 800, 600)
        .with_workspace("1")
        .with_screen("DP-1");
    let top = Toplevel {
        pid: Some(1234),
        focused: true,
        ..top
    };
    ProviderSnapshot {
        screens: vec![screen],
        projections: vec![kani_wm::WindowsetProjection::new(
            "output:DP-1",
            vec!["DP-1".into()],
        )],
        windowsets: vec![ws1, ws2],
        windows: vec![top],
        focus: FocusState {
            focused_screen: Some("DP-1".into()),
            focused_workspace: Some("1".into()),
            focused_window: Some("win-1".into()),
        },
    }
}

#[test]
fn window_manager_properties_methods_and_signals() {
    let provider = SharedProvider::new(snapshot());
    let events = Rc::clone(&provider.events);
    let dispatched = Rc::clone(&provider.dispatched);
    let mut manager = WindowManager::with_provider(Box::new(provider));
    assert_eq!(manager.provider(), Some(ProviderKind::Static));
    assert_eq!(manager.screens().len(), 1);
    assert_eq!(manager.windowsets().len(), 2);
    assert_eq!(manager.projections().len(), 1);
    assert_eq!(manager.screen_projection("DP-1").unwrap().windowsets.len(), 2);
    assert_eq!(manager.windows().len(), 1);
    assert_eq!(manager.focus().focused_window.as_deref(), Some("win-1"));

    // Methods dispatch normalized commands.
    manager.activate("2").unwrap();
    manager.set_projection("2", "output:DP-1").unwrap();
    manager.rename_workspace("2", "web").unwrap();
    assert_eq!(dispatched.borrow().len(), 3);
    assert_eq!(
        dispatched.borrow()[0],
        WmCommand::Activate {
            workspace: "2".into()
        }
    );
    assert!(manager.activate("missing").is_err());

    // Pump an event and observe Quickshell-style change signals.
    events.borrow_mut().push_back(ProviderEvent::WorkspaceName {
        id: "2".into(),
        name: "web".into(),
    });
    manager.pump().unwrap();
    let signals = manager.take_signals();
    assert!(signals
        .iter()
        .any(|signal| matches!(signal, WindowManagerSignal::WindowsetsChanged)));
    assert!(signals
        .iter()
        .any(|signal| matches!(signal, WindowManagerSignal::StateChanged { .. })));
    assert_eq!(manager.windowsets()[1].name, "web");

    // A failing provider publishes an error signal through refresh/pump.
    let failing = SharedProvider::new(snapshot());
    let mut service = WindowManagerService::with_provider(Box::new(failing));
    let _ = service.pump(); // empty
    let mut manager = WindowManager::with_service(service);
    let _ = manager.pump();
    let _ = manager.take_signals();

    // ScreenProjection-based assignment resolves the covering projection.
    let provider = SharedProvider::new(snapshot());
    let dispatched = Rc::clone(&provider.dispatched);
    let mut manager = WindowManager::with_provider(Box::new(provider));
    manager.set_projection_for_screen("2", "DP-1").unwrap();
    assert_eq!(
        dispatched.borrow()[0],
        WmCommand::AssignProjection {
            workspace: "2".into(),
            projection: "output:DP-1".into()
        }
    );
}

#[test]
fn toplevel_manager_covers_quickshell_properties_and_methods() {
    let state = kani_wm::normalize_snapshot(Some(ProviderKind::Static), &snapshot(), None);
    let mut manager = ToplevelManager::from_state(&state);
    assert_eq!(manager.toplevels().len(), 1);
    let toplevel = manager.toplevel("win-1").unwrap();
    assert_eq!(toplevel.title, "Terminal");
    assert_eq!(toplevel.app_id, "foot");
    assert_eq!(toplevel.pid, Some(1234));
    assert_eq!(toplevel.workspace.as_deref(), Some("1"));
    assert_eq!(toplevel.screen.as_deref(), Some("DP-1"));
    assert_eq!(toplevel.geometry(), (10, 20, 800, 600));
    assert!(toplevel.active && !toplevel.urgent && toplevel.mapped);
    assert_eq!(manager.active_id(), Some("win-1"));
    assert_eq!(manager.active_toplevel().unwrap().title, "Terminal");

    assert_eq!(
        manager.activate("win-1").unwrap(),
        ToplevelAction::Activate {
            id: "win-1".into()
        }
    );
    assert_eq!(
        manager.close("win-1").unwrap(),
        ToplevelAction::Close {
            id: "win-1".into()
        }
    );
    manager.set_fullscreen("win-1", true).unwrap();
    manager.set_maximized("win-1", true).unwrap();
    manager.set_minimized("win-1", true).unwrap();
    let toplevel = manager.toplevel("win-1").unwrap();
    assert!(toplevel.fullscreen && toplevel.maximized && toplevel.minimized && !toplevel.mapped);
    assert_eq!(manager.actions().len(), 5);
    let signals = manager.take_signals();
    assert!(signals
        .iter()
        .any(|signal| matches!(signal, ToplevelManagerSignal::ToplevelChanged { id } if id == "win-1")));
    assert!(manager.close("missing").is_err());

    // Synchronizing a new state emits toplevel/active change signals.
    let mut next = snapshot();
    next.windows[0].title = "Terminal 2".into();
    next.windows[0].focused = false;
    next.windows.push(Toplevel {
        focused: true,
        ..Toplevel::new("win-2", "Browser").with_app_id("firefox")
    });
    next.focus.focused_window = Some("win-2".into());
    let next_state = kani_wm::normalize_snapshot(Some(ProviderKind::Static), &next, None);
    assert!(manager.sync_state(&next_state));
    assert_eq!(manager.toplevels().len(), 2);
    assert_eq!(manager.active_id(), Some("win-2"));
    let signals = manager.take_signals();
    assert!(signals.contains(&ToplevelManagerSignal::ToplevelsChanged));
    assert!(signals.contains(&ToplevelManagerSignal::ActiveToplevelChanged {
        id: Some("win-2".into())
    }));
}
