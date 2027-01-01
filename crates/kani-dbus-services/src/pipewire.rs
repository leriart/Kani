//! PipeWire/WirePlumber subprocess client (re-export of the shared
//! `kani-shell` implementation).
//!
//! The client parses `pw-dump` JSON and applies volume/mute/default changes
//! through `wpctl`, with injectable command runners for headless tests.

pub use kani_shell::services::pipewire_client::*;

use std::sync::mpsc::{Receiver, Sender};
use std::time::Duration;

/// Convenience service owning a background pipewire poller.
pub struct PipeWireService {
    events: Receiver<PipeWireEvent>,
    requests: Option<Sender<PipeWireRequest>>,
    poller: Option<PipeWirePoller>,
    last_snapshot: PipeWireSnapshot,
}

impl PipeWireService {
    /// Starts a polling service backed by `pw-dump`/`wpctl`.
    pub fn spawn(interval: Duration) -> Self {
        Self::spawn_client(PipeWireClient::system(), interval)
    }

    /// Starts a polling service over an injected client (tests).
    pub fn spawn_client<R: CommandRunner + 'static>(
        client: PipeWireClient<R>,
        interval: Duration,
    ) -> Self {
        let (events_tx, events_rx) = std::sync::mpsc::channel();
        let (request_tx, poller) = spawn_pipewire_worker(client, interval, events_tx);
        Self {
            events: events_rx,
            requests: Some(request_tx),
            poller: Some(poller),
            last_snapshot: PipeWireSnapshot::default(),
        }
    }

    /// Drains events from the worker thread.
    pub fn tick(&mut self) -> Vec<PipeWireEvent> {
        self.events.try_iter().collect()
    }

    /// Queues a mutation for the worker thread (never blocks the caller).
    pub fn request(&self, request: PipeWireRequest) -> bool {
        self.requests
            .as_ref()
            .is_some_and(|tx| tx.send(request).is_ok())
    }

    pub fn last_snapshot(&self) -> &PipeWireSnapshot {
        &self.last_snapshot
    }

    pub fn stop(&mut self) {
        self.requests.take();
        if let Some(mut poller) = self.poller.take() {
            poller.stop();
        }
    }

    pub fn is_running(&self) -> bool {
        self.poller.as_ref().is_some_and(PipeWirePoller::is_running)
    }
}

impl Drop for PipeWireService {
    fn drop(&mut self) {
        self.stop();
    }
}
