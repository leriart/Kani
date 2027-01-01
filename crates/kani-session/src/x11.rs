//! Minimal X11 session adapter: converts `kani-session` window configs into
//! `kani_wayland::x11` window specs and drives an `X11Session`.
//!
//! Constructing an adapter does not connect; use [`X11SessionAdapter::connect`]
//! explicitly or inject a transport with [`X11SessionAdapter::from_transport`].

use std::collections::BTreeMap;

use kani_wayland::x11::{
    WindowClass, WindowType, X11Client, X11Error, X11Geometry, X11Session, X11SessionEvent,
    X11State, X11WindowSpec,
};
use kani_wayland::{ClientConfig, Transport};

use crate::model::{SessionPlan, WindowConfig, WindowKey, WindowRole};

pub use kani_wayland::x11::{
    DisplayTarget, EwmhAtoms, X11Action, X11Event, X11InputEvent, X11InputState, X11Output,
    X11Window,
};

/// Convert a logical session window configuration into an X11 window spec.
///
/// Anchors and margins are resolved against `screen_size` when provided
/// (bars/docks otherwise fall back to a minimal non-zero window).
pub fn window_spec_from_config(
    config: &WindowConfig,
    screen_size: Option<(u32, u32)>,
) -> X11WindowSpec {
    let (screen_w, screen_h) = screen_size.unwrap_or((1920, 1080));
    let left = config.anchors.contains(kani_wayland::Anchors::LEFT);
    let right = config.anchors.contains(kani_wayland::Anchors::RIGHT);
    let top = config.anchors.contains(kani_wayland::Anchors::TOP);
    let bottom = config.anchors.contains(kani_wayland::Anchors::BOTTOM);
    let margins = config.margins;
    let (mut width, mut height) = config.size.unwrap_or((0, 0));
    if width == 0 {
        width = if left && right {
            screen_w
                .saturating_sub(margins.left.max(0) as u32)
                .saturating_sub(margins.right.max(0) as u32)
                .max(1)
        } else {
            1
        };
    }
    if height == 0 {
        height = if top && bottom {
            screen_h
                .saturating_sub(margins.top.max(0) as u32)
                .saturating_sub(margins.bottom.max(0) as u32)
                .max(1)
        } else {
            1
        };
    }
    let x = if left {
        margins.left
    } else if right {
        screen_w as i32 - width as i32 - margins.right
    } else {
        0
    };
    let y = if top {
        margins.top
    } else if bottom {
        screen_h as i32 - height as i32 - margins.bottom
    } else {
        0
    };
    let window_type = match config.role {
        WindowRole::Bar
        | WindowRole::Dock
        | WindowRole::ScreenCorner
        | WindowRole::Notch
        | WindowRole::SessionLock => WindowType::Dock,
        WindowRole::Wallpaper | WindowRole::Visualizer => WindowType::Desktop,
        WindowRole::Popup => WindowType::Dialog,
        WindowRole::Utility | WindowRole::Floating => WindowType::Normal,
    };
    let title = if config.namespace.is_empty() {
        config.instance.clone()
    } else {
        config.namespace.clone()
    };
    let mut spec = X11WindowSpec {
        x: x as i16,
        y: y as i16,
        width: width as u16,
        height: height as u16,
        ..X11WindowSpec::new(width as u16, height as u16)
    };
    spec.override_redirect = matches!(
        config.role,
        WindowRole::Bar
            | WindowRole::Dock
            | WindowRole::Wallpaper
            | WindowRole::Visualizer
            | WindowRole::ScreenCorner
            | WindowRole::Notch
    );
    spec.class = WindowClass::InputOutput;
    spec.title = Some(title);
    spec.instance_name = Some("kani".into());
    spec.class_name = Some(if config.namespace.is_empty() {
        "Kani".into()
    } else {
        config.namespace.clone()
    });
    spec.window_type = window_type;
    spec.apply_window_type = true;
    spec.workspace = Some(0);
    spec
}

/// Session adapter that applies a [`SessionPlan`] to an X11 connection.
pub struct X11SessionAdapter {
    session: X11Session,
    windows: BTreeMap<WindowKey, u32>,
}

impl X11SessionAdapter {
    /// Connect explicitly to `display` (`:0`, `host:0`, ...).
    pub fn connect(display: &str) -> Result<Self, X11Error> {
        Ok(Self::from_session(X11Session::connect(display)?))
    }

    /// Connect to `display` with an explicit client configuration.
    pub fn connect_with_config(display: &str, config: ClientConfig) -> Result<Self, X11Error> {
        Ok(Self::from_session(X11Session::connect_with_config(
            display, config,
        )?))
    }

    /// Wrap an already-connected X11 session.
    pub fn from_session(session: X11Session) -> Self {
        Self {
            session,
            windows: BTreeMap::new(),
        }
    }

    /// Handshake over an injected transport (used by tests/mocks).
    pub fn from_transport(
        transport: Box<dyn Transport>,
        config: ClientConfig,
    ) -> Result<Self, X11Error> {
        Ok(Self::from_session(X11Session::from_transport(
            transport, config,
        )?))
    }

    /// Wrap an X11 client that has already completed setup.
    pub fn from_client(client: X11Client) -> Self {
        Self::from_session(X11Session::from_client(client))
    }

    pub fn session(&self) -> &X11Session {
        &self.session
    }

    pub fn session_mut(&mut self) -> &mut X11Session {
        &mut self.session
    }

    pub fn state(&self) -> &X11State {
        self.session.state()
    }

    pub fn state_mut(&mut self) -> &mut X11State {
        self.session.state_mut()
    }

    pub fn windows(&self) -> &BTreeMap<WindowKey, u32> {
        &self.windows
    }

    /// Create and map the windows described by `plan`, replacing previously
    /// created adapter windows. Returns the X11 window ids in plan order.
    pub fn apply_plan(
        &mut self,
        plan: &SessionPlan,
        screen_size: Option<(u32, u32)>,
    ) -> Result<Vec<u32>, X11Error> {
        let existing: Vec<u32> = self.windows.values().copied().collect();
        for id in existing {
            let _ = self.session.destroy_window(id);
        }
        self.windows.clear();
        let mut ids = Vec::new();
        for config in &plan.windows {
            let spec = window_spec_from_config(config, screen_size);
            let id = self.session.create_window(&spec)?;
            if config.visible {
                self.session.map_window(id)?;
            }
            self.windows.insert(config.key(), id);
            ids.push(id);
        }
        Ok(ids)
    }

    pub fn poll_events(
        &mut self,
        timeout: std::time::Duration,
    ) -> Result<Vec<X11SessionEvent>, X11Error> {
        self.session.poll_events(timeout)
    }

    pub fn take_events(&mut self) -> Vec<X11SessionEvent> {
        self.session.take_events()
    }

    pub fn window_id_for(&self, key: &WindowKey) -> Option<u32> {
        self.windows.get(key).copied()
    }

    pub fn geometry(&self, id: u32) -> Option<X11Geometry> {
        self.session
            .state()
            .window(id)
            .map(|window| window.geometry)
    }
}
