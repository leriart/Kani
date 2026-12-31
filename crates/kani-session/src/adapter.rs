//! Explicit adapter for applying session plans to the real `WaylandClient`.
//!
//! Constructing a [`WaylandAdapter`] calls [`kani_wayland::WaylandClient::connect`]
//! and therefore touches the live Wayland session.  Tests never call it; they
//! use `Session<EventLoop>` (implemented via [`crate::backend::WindowBackend`])
//! instead.

use std::ops::{Deref, DerefMut};

use kani_wayland::{ClientError, WaylandClient};

use crate::model::{ScreenInfo, SessionPlan};
use crate::session::{Session, SessionError};

/// Live Wayland session adapter.
///
/// ```ignore
/// let mut session = WaylandAdapter::connect()?;
/// session.add_screen(screen);
/// session.apply_plan(&plan)?;
/// session.flush()?;
/// ```
pub struct WaylandAdapter {
    session: Session<WaylandClient>,
}

impl WaylandAdapter {
    /// Connect to the session compositor explicitly.
    pub fn connect() -> Result<Self, ClientError> {
        let client = WaylandClient::connect()?;
        Ok(Self {
            session: Session::new(client),
        })
    }

    /// Build an adapter from an already-connected client.
    pub fn from_client(client: WaylandClient) -> Self {
        Self {
            session: Session::new(client),
        }
    }

    pub fn session(&self) -> &Session<WaylandClient> {
        &self.session
    }

    pub fn session_mut(&mut self) -> &mut Session<WaylandClient> {
        &mut self.session
    }

    pub fn add_screen(&mut self, screen: ScreenInfo) {
        self.session.add_screen(screen);
    }

    /// Apply a planned window set to the live client, executing the emitted
    /// protocol actions through `WaylandClient`.
    pub fn apply_plan(&mut self, plan: &SessionPlan) -> Result<Vec<crate::session::WindowId>, SessionError> {
        self.session.apply_plan(plan)
    }

    pub fn set_fullscreen(&mut self, output: &str, fullscreen: bool) -> Result<(), SessionError> {
        self.session.set_fullscreen(output, fullscreen)
    }

    pub fn set_game_mode(&mut self, enabled: bool) -> Result<(), SessionError> {
        self.session.set_game_mode(enabled)
    }

    pub fn flush(&mut self) -> Result<(), SessionError> {
        self.session.flush()
    }

    pub fn shutdown(&mut self) -> Result<(), SessionError> {
        self.session.shutdown()
    }

    /// Drain frame readiness notifications from the real client.
    pub fn take_frame_ready(&mut self) -> Vec<kani_wayland::FrameInfo> {
        self.session.backend_mut().take_frame_ready()
    }
}

impl Deref for WaylandAdapter {
    type Target = Session<WaylandClient>;

    fn deref(&self) -> &Self::Target {
        &self.session
    }
}

impl DerefMut for WaylandAdapter {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.session
    }
}

/// Convenience function: connect and create a live session adapter.
pub fn connect_wayland_session() -> Result<WaylandAdapter, ClientError> {
    WaylandAdapter::connect()
}

/// Compile-time check that the live adapter type is exposed without connecting.
#[allow(dead_code)]
fn _adapter_type_check() {
    let _connect: fn() -> Result<WaylandAdapter, ClientError> = WaylandAdapter::connect;
    let _from_client: fn(WaylandClient) -> WaylandAdapter = WaylandAdapter::from_client;
    let _connect_fn: fn() -> Result<WaylandAdapter, ClientError> = connect_wayland_session;
}
