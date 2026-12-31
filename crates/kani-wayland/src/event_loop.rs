//! Headless event loop driver.
//!
//! The loop owns a [`CompositorState`] and an injectable event queue.  Tests
//! and embedders can drive it with simulated compositor events; the real
//! Wayland client uses the same state machine but feeds events from the
//! protocol dispatch instead of [`EventLoop::push_event`].  Creating an
//! `EventLoop` never opens a socket or touches the Wayland session.

use std::collections::VecDeque;

use crate::input::InputRegion;
use crate::state::{
    Action, CompositorEvent, CompositorState, PopupId, PopupSpec, StateConfig, StateError,
    SurfaceId,
};
use crate::spec::WindowSpec;

/// Queue-driven headless event loop.
#[derive(Debug, Clone)]
pub struct EventLoop {
    state: CompositorState,
    queue: VecDeque<CompositorEvent>,
    processed: u64,
}

impl Default for EventLoop {
    fn default() -> Self {
        Self::new()
    }
}

impl EventLoop {
    /// Create a loop with default state configuration.
    pub fn new() -> Self {
        Self::with_config(StateConfig::default())
    }

    /// Create a loop with custom state configuration.
    pub fn with_config(config: StateConfig) -> Self {
        Self {
            state: CompositorState::new(config),
            queue: VecDeque::new(),
            processed: 0,
        }
    }

    pub fn state(&self) -> &CompositorState {
        &self.state
    }

    pub fn state_mut(&mut self) -> &mut CompositorState {
        &mut self.state
    }

    /// Number of queued events not yet processed.
    pub fn pending_events(&self) -> usize {
        self.queue.len()
    }

    /// Total events processed since creation.
    pub fn processed_events(&self) -> u64 {
        self.processed
    }

    /// Enqueue a simulated compositor event.
    pub fn push_event(&mut self, event: CompositorEvent) {
        self.queue.push_back(event);
    }

    /// Enqueue several simulated compositor events.
    pub fn push_events(&mut self, events: impl IntoIterator<Item = CompositorEvent>) {
        self.queue.extend(events);
    }

    /// Process a single queued event and return the actions it produced.
    pub fn step(&mut self) -> Option<Vec<Action>> {
        let event = self.queue.pop_front()?;
        self.state.handle_event(event);
        self.processed += 1;
        Some(self.state.take_actions())
    }

    /// Drain the event queue and return all actions produced.
    pub fn process_pending(&mut self) -> Vec<Action> {
        while let Some(event) = self.queue.pop_front() {
            self.state.handle_event(event);
            self.processed += 1;
        }
        self.state.take_actions()
    }

    /// Drain queued actions from direct state method calls.
    pub fn take_actions(&mut self) -> Vec<Action> {
        self.state.take_actions()
    }

    /// Create a surface directly on the state machine.
    pub fn create_surface(&mut self, spec: WindowSpec) -> Result<SurfaceId, StateError> {
        self.state.create_surface(spec)
    }

    /// Reload a surface directly.
    pub fn reload_surface(
        &mut self,
        surface: SurfaceId,
        spec: WindowSpec,
    ) -> Result<(), StateError> {
        self.state.reload_surface(surface, spec)
    }

    /// Close/destroy a surface directly.
    pub fn close_surface(&mut self, surface: SurfaceId) -> Result<(), StateError> {
        self.state.close_surface(surface)
    }

    /// Update a surface input region directly.
    pub fn set_input_region(
        &mut self,
        surface: SurfaceId,
        region: InputRegion,
    ) -> Result<(), StateError> {
        self.state.set_input_region(surface, region)
    }

    /// Create an xdg popup directly.
    pub fn create_popup(&mut self, spec: PopupSpec) -> Result<PopupId, StateError> {
        self.state.create_popup(spec)
    }

    /// Close an xdg popup directly.
    pub fn close_popup(&mut self, popup: PopupId) -> Result<(), StateError> {
        self.state.close_popup(popup)
    }

    /// Request a frame callback for a surface.
    pub fn request_frame(&mut self, surface: SurfaceId) -> Result<bool, StateError> {
        self.state.request_frame(surface)
    }

    /// Permanently forget a closed/destroyed surface slot.
    pub fn discard_surface(&mut self, surface: SurfaceId) -> bool {
        self.state.discard_surface(surface)
    }
}
