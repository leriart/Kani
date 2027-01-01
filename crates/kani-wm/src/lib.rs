// SPDX-License-Identifier: AGPL-3.0-only
//! Unified `Quickshell.WindowManager`-compatible backend abstraction for Kani.
//!
//! The crate models windowsets (workspaces/tags), windowset projections,
//! per-screen projections, toplevel windows, focus state and generic workspace
//! layout projections, and combines provider events through
//! [`WindowManagerService`]. Providers are injectable through the
//! [`WmProvider`] trait and selected by the [`ProviderRegistry`] using
//! environment/socket detection.
//!
//! No provider connects to a live socket from a constructor or from this
//! crate's tests: live entry points are explicit `connect()` calls, and all
//! parsing, codec, mapping, projection and diff tests run headless against
//! synthetic fixtures and mock transports.
//!
//! # Example
//!
//! ```
//! use kani_wm::{ProviderSnapshot, ProviderKind, StaticProvider, WindowManagerService, Windowset};
//!
//! let mut snapshot = ProviderSnapshot::default();
//! snapshot.windowsets.push(
//!     Windowset::new("1", "1")
//!         .with_coordinates(vec![0])
//!         .with_active(true),
//! );
//! let mut service =
//!     WindowManagerService::with_provider(Box::new(StaticProvider::new(snapshot)));
//! assert_eq!(service.state().provider, Some(ProviderKind::Static));
//! assert_eq!(service.windowsets().len(), 1);
//! assert_eq!(service.windowsets()[0].name, "1");
//! ```

pub mod diff;
pub mod error;
pub mod model;
pub mod provider;
pub mod providers;
pub mod quickshell;
pub mod registry;
pub mod service;

pub use diff::{
    diff_states, ChangeSet, ProjectionChange, ProjectionField, ToplevelChange, ToplevelField,
    WindowsetChange, WindowsetField,
};
pub use error::{Result, WmError};
pub use model::{
    Degradation, DegradationCode, FocusState, LayoutAxis, Screen, ScreenProjection, Toplevel,
    Windowset, WindowsetProjection, WindowsetProjection as Workgroup, Workspace, WorkspaceLayout,
    WorkspaceLayoutCell, WmState,
};
pub use provider::{
    ProviderCapabilities, ProviderEvent, ProviderKind, ProviderSnapshot, WmCommand, WmProvider,
};
pub use providers::ext_workspace::{ExtWorkspaceAdapter, ExtWorkspaceProvider};
pub use providers::hyprland::HyprlandProvider;
pub use providers::i3::I3Provider;
pub use providers::niri::NiriProvider;
pub use providers::static_provider::StaticProvider;
pub use quickshell::{
    ToplevelAction, ToplevelHandle, ToplevelManager, ToplevelManagerSignal, WindowManager,
    WindowManagerSignal,
};
pub use registry::{ProviderRegistry, WmEnvironment};
pub use service::{normalize_snapshot, ListenerId, ServiceEvent, WindowManagerService};
