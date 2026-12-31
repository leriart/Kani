// SPDX-License-Identifier: AGPL-3.0-only
//! Deterministic in-memory provider for tests and embedders.

use std::collections::VecDeque;

use crate::error::{Result, WmError};
use crate::provider::{
    ProviderCapabilities, ProviderEvent, ProviderKind, ProviderSnapshot, WmCommand, WmProvider,
};

/// In-memory provider whose snapshot, events and command log are fully
/// controllable from tests.
pub struct StaticProvider {
    kind: ProviderKind,
    capabilities: ProviderCapabilities,
    snapshot: ProviderSnapshot,
    pending: VecDeque<ProviderEvent>,
    dispatched: Vec<WmCommand>,
    fail_next_poll: Option<WmError>,
    fail_next_snapshot: Option<WmError>,
    fail_next_dispatch: Option<WmError>,
}

impl StaticProvider {
    pub fn new(snapshot: ProviderSnapshot) -> Self {
        Self {
            kind: ProviderKind::Static,
            capabilities: ProviderCapabilities::all(),
            snapshot,
            pending: VecDeque::new(),
            dispatched: Vec::new(),
            fail_next_poll: None,
            fail_next_snapshot: None,
            fail_next_dispatch: None,
        }
    }

    pub fn with_kind(mut self, kind: ProviderKind) -> Self {
        self.kind = kind;
        self
    }

    pub fn with_capabilities(mut self, capabilities: ProviderCapabilities) -> Self {
        self.capabilities = capabilities;
        self
    }

    /// Queue one provider event to be returned by the next `poll_events()`.
    pub fn push_event(&mut self, event: ProviderEvent) {
        self.pending.push_back(event);
    }

    /// Replace the snapshot returned by future `snapshot()` calls.
    pub fn set_snapshot(&mut self, snapshot: ProviderSnapshot) {
        self.snapshot = snapshot;
    }

    /// Commands received through `dispatch()` so far.
    pub fn dispatched(&self) -> &[WmCommand] {
        &self.dispatched
    }

    pub fn clear_dispatched(&mut self) {
        self.dispatched.clear();
    }

    pub fn fail_next_poll(&mut self, error: WmError) {
        self.fail_next_poll = Some(error);
    }

    pub fn fail_next_snapshot(&mut self, error: WmError) {
        self.fail_next_snapshot = Some(error);
    }

    pub fn fail_next_dispatch(&mut self, error: WmError) {
        self.fail_next_dispatch = Some(error);
    }
}

impl WmProvider for StaticProvider {
    fn kind(&self) -> ProviderKind {
        self.kind
    }

    fn capabilities(&self) -> ProviderCapabilities {
        self.capabilities
    }

    fn snapshot(&mut self) -> Result<ProviderSnapshot> {
        if let Some(error) = self.fail_next_snapshot.take() {
            return Err(error);
        }
        Ok(self.snapshot.clone())
    }

    fn poll_events(&mut self) -> Result<Vec<ProviderEvent>> {
        if let Some(error) = self.fail_next_poll.take() {
            return Err(error);
        }
        Ok(self.pending.drain(..).collect())
    }

    fn dispatch(&mut self, command: &WmCommand) -> Result<()> {
        if let Some(error) = self.fail_next_dispatch.take() {
            return Err(error);
        }
        self.dispatched.push(command.clone());
        Ok(())
    }
}

impl Default for StaticProvider {
    fn default() -> Self {
        Self::new(ProviderSnapshot::default())
    }
}
