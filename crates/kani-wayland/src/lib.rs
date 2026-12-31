//! Pure-Rust Wayland client and windowing model for Kani.
//!
//! `kani-wayland` provides the window configuration types compatible with
//! Quickshell's `PanelWindow`, a compositor-independent state machine for
//! layer-shell/xdg surfaces (configure/ack, close/reload, multi-output,
//! fractional scale, popups, input regions and surface recycling), and a real
//! `wayland-client` backend behind an explicit [`WaylandClient::connect`]
//! call.
//!
//! Nothing in this crate touches the live Wayland session unless
//! [`WaylandClient::connect`] is called explicitly; the state machine and
//! [`EventLoop`] can be driven headlessly with injected events.
//!
//! # Example
//!
//! ```
//! use kani_wayland::{Anchors, EventLoop, Layer, WindowSpec};
//!
//! let mut loop_ = EventLoop::new();
//! let spec = WindowSpec::for_namespace("panel")
//!     .with_anchors(Anchors::TOP | Anchors::LEFT | Anchors::RIGHT)
//!     .with_size(1920, 32)
//!     .with_exclusive_zone(32);
//! let panel = loop_.create_surface(spec).unwrap();
//! let _ = loop_.take_actions();
//! let _ = Layer::Top;
//! let _ = panel;
//! ```

pub mod client;
pub mod event_loop;
pub mod handle;
pub mod input;
pub mod pool;
pub mod scale;
pub mod spec;
pub mod state;

pub use client::{ClientError, FrameInfo, SurfaceCapabilities, WaylandClient};
pub use event_loop::EventLoop;
pub use handle::SurfaceHandle;
pub use input::{InputRegion, Rect};
pub use pool::{AcquiredSlot, PoolSlot, SurfaceKey, SurfacePool};
pub use scale::{ScaleSnapshot, ScaleState, configured_size, xdg_configured_size};
pub use spec::{
    Anchors, ExclusiveZonePolicy, KeyboardInteractivity, Layer, Margins, NamespaceClass,
    ResolvedSpec, SpecError, SurfaceKind, WindowSpec,
};
pub use state::{
    Action, CompositorEvent, CompositorState, FocusTarget, GlobalInfo, KeyEvent, KeyState,
    OutputId, OutputInfo, PopupId, PopupPhase, PopupSpec, PopupState, StateConfig, StateError,
    SurfaceId, SurfacePhase, SurfaceState,
};
