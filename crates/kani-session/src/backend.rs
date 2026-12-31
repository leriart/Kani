//! Backend abstraction for applying session plans either to the headless
//! `kani_wayland::EventLoop` (tests) or to a real `WaylandClient` behind an
//! explicit connect call (frontends).

use kani_wayland::{
    Action, ClientError, CompositorEvent, EventLoop, InputRegion, PopupId, PopupSpec,
    StateError, SurfaceId, SurfacePhase, WaylandClient, WindowSpec,
};

/// Error returned by a session backend.
#[derive(Debug, Clone, PartialEq)]
pub enum BackendError {
    /// Pure state-machine error (also used by the headless event loop).
    State(StateError),
    /// Real Wayland client error rendered as text.
    Client(String),
}

impl std::fmt::Display for BackendError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BackendError::State(err) => write!(f, "{err}"),
            BackendError::Client(err) => write!(f, "{err}"),
        }
    }
}

impl std::error::Error for BackendError {}

impl From<StateError> for BackendError {
    fn from(value: StateError) -> Self {
        BackendError::State(value)
    }
}

impl From<ClientError> for BackendError {
    fn from(value: ClientError) -> Self {
        BackendError::Client(value.to_string())
    }
}

/// Operations the session needs from a protocol backend.
///
/// Implemented by [`kani_wayland::EventLoop`] for deterministic headless
/// tests and by [`kani_wayland::WaylandClient`] for the live compositor.
/// Nothing in the trait opens a Wayland connection; connecting is always an
/// explicit frontend call (`WaylandClient::connect` / `WaylandAdapter::connect`).
pub trait WindowBackend {
    fn create_surface(&mut self, spec: WindowSpec) -> Result<SurfaceId, BackendError>;
    fn reload_surface(&mut self, surface: SurfaceId, spec: WindowSpec) -> Result<(), BackendError>;
    fn close_surface(&mut self, surface: SurfaceId) -> Result<(), BackendError>;
    fn set_input_region(
        &mut self,
        surface: SurfaceId,
        region: InputRegion,
    ) -> Result<(), BackendError>;
    fn create_popup(&mut self, spec: PopupSpec) -> Result<PopupId, BackendError>;
    fn close_popup(&mut self, popup: PopupId) -> Result<(), BackendError>;
    fn request_frame(&mut self, surface: SurfaceId) -> Result<bool, BackendError>;

    /// Permanently drop a closed/destroyed slot from the model.
    fn discard_surface(&mut self, _surface: SurfaceId) -> bool {
        false
    }

    /// Headless-only event injection.  The live client gets events from the
    /// protocol dispatcher instead and returns no actions.
    fn inject_event(&mut self, _event: CompositorEvent) -> Vec<Action> {
        Vec::new()
    }

    /// Drain pending protocol actions (headless inspection; the live client
    /// consumes/executes actions internally so this is empty).
    fn take_actions(&mut self) -> Vec<Action> {
        Vec::new()
    }

    fn surface_phase(&self, _surface: SurfaceId) -> Option<SurfacePhase> {
        None
    }

    fn flush(&mut self) -> Result<(), BackendError> {
        Ok(())
    }
}

impl WindowBackend for EventLoop {
    fn create_surface(&mut self, spec: WindowSpec) -> Result<SurfaceId, BackendError> {
        EventLoop::create_surface(self, spec).map_err(BackendError::from)
    }

    fn reload_surface(&mut self, surface: SurfaceId, spec: WindowSpec) -> Result<(), BackendError> {
        EventLoop::reload_surface(self, surface, spec).map_err(BackendError::from)
    }

    fn close_surface(&mut self, surface: SurfaceId) -> Result<(), BackendError> {
        EventLoop::close_surface(self, surface).map_err(BackendError::from)
    }

    fn set_input_region(
        &mut self,
        surface: SurfaceId,
        region: InputRegion,
    ) -> Result<(), BackendError> {
        EventLoop::set_input_region(self, surface, region).map_err(BackendError::from)
    }

    fn create_popup(&mut self, spec: PopupSpec) -> Result<PopupId, BackendError> {
        EventLoop::create_popup(self, spec).map_err(BackendError::from)
    }

    fn close_popup(&mut self, popup: PopupId) -> Result<(), BackendError> {
        EventLoop::close_popup(self, popup).map_err(BackendError::from)
    }

    fn request_frame(&mut self, surface: SurfaceId) -> Result<bool, BackendError> {
        EventLoop::request_frame(self, surface).map_err(BackendError::from)
    }

    fn discard_surface(&mut self, surface: SurfaceId) -> bool {
        EventLoop::discard_surface(self, surface)
    }

    fn inject_event(&mut self, event: CompositorEvent) -> Vec<Action> {
        self.push_event(event);
        self.process_pending()
    }

    fn take_actions(&mut self) -> Vec<Action> {
        EventLoop::take_actions(self)
    }

    fn surface_phase(&self, surface: SurfaceId) -> Option<SurfacePhase> {
        self.state().surface(surface).map(|state| state.phase)
    }

    fn flush(&mut self) -> Result<(), BackendError> {
        Ok(())
    }
}

impl WindowBackend for WaylandClient {
    fn create_surface(&mut self, spec: WindowSpec) -> Result<SurfaceId, BackendError> {
        WaylandClient::create_surface(self, spec).map_err(BackendError::from)
    }

    fn reload_surface(&mut self, surface: SurfaceId, spec: WindowSpec) -> Result<(), BackendError> {
        WaylandClient::reload_surface(self, surface, spec).map_err(BackendError::from)
    }

    fn close_surface(&mut self, surface: SurfaceId) -> Result<(), BackendError> {
        WaylandClient::close_surface(self, surface).map_err(BackendError::from)
    }

    fn set_input_region(
        &mut self,
        surface: SurfaceId,
        region: InputRegion,
    ) -> Result<(), BackendError> {
        WaylandClient::set_input_region(self, surface, region).map_err(BackendError::from)
    }

    fn create_popup(&mut self, spec: PopupSpec) -> Result<PopupId, BackendError> {
        WaylandClient::create_popup(self, spec).map_err(BackendError::from)
    }

    fn close_popup(&mut self, popup: PopupId) -> Result<(), BackendError> {
        WaylandClient::close_popup(self, popup).map_err(BackendError::from)
    }

    fn request_frame(&mut self, surface: SurfaceId) -> Result<bool, BackendError> {
        WaylandClient::request_frame(self, surface).map_err(BackendError::from)
    }

    fn discard_surface(&mut self, surface: SurfaceId) -> bool {
        WaylandClient::discard_surface(self, surface)
    }

    fn surface_phase(&self, surface: SurfaceId) -> Option<SurfacePhase> {
        WaylandClient::state(self)
            .surface(surface)
            .map(|state| state.phase)
    }

    fn flush(&mut self) -> Result<(), BackendError> {
        WaylandClient::flush(self).map_err(BackendError::from)
    }
}
