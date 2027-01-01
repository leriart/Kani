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
pub mod clipboard;
pub mod event_loop;
pub mod handle;
pub mod ime;
pub mod input;
pub mod pointer;
pub mod pool;
pub mod popup;
pub mod protocols;
pub mod raw;
pub mod scale;
pub mod spec;
pub mod state;
pub mod x11;
pub mod xkb;

pub use client::{
    ClientError, FrameInfo, PollReadable, SurfaceCapabilities, WaylandClient, WorkspaceGroupInfo,
    WorkspaceInfo, WorkspaceState,
};
pub use clipboard::{
    ClipboardContent, ClipboardError, ClipboardEvent, ClipboardHistoryEntry, ClipboardOffer,
    ClipboardRequest, ClipboardState, ClipboardTransfer, DndAction, DndState, OfferId, OfferOrigin,
    SelectionKind, SelectionOwner, SelectionState, TransferId, DEFAULT_MAX_HISTORY,
    DEFAULT_MAX_TRANSFER_BYTES, MIME_HTML, MIME_PNG, MIME_TEXT, MIME_TEXT_PLAIN, MIME_URI_LIST,
    MIME_UTF8,
};
pub use event_loop::EventLoop;
pub use handle::SurfaceHandle;
pub use ime::{
    content_hint, content_purpose, AppliedTextEdit, ContentType, DispatchOutcome,
    EngineInputAdapter, InputMethodEvent, InputMethodRequest, InputMethodState, KeyTextDispatch,
    Preedit, SurroundingText, TextChangeCause, TextInputEvent, TextInputRequest, TextInputState,
};
pub use input::{InputRegion, Rect};
pub use pointer::{
    ActiveGesture, AxisSource, AxisValue, DetectedGesture, GestureConfig, GestureError,
    GestureEvent, GestureKind, GesturePhase, GestureState, GestureSummary, InputRouter,
    PointerAxis, PointerEvent, PointerFrame, PointerState, TouchEvent, TouchFrame,
    TouchGestureRecognizer, TouchPoint, TouchState, BTN_BACK, BTN_EXTRA, BTN_FORWARD, BTN_LEFT,
    BTN_MIDDLE, BTN_RIGHT, BTN_SIDE, BTN_TASK,
};
pub use pool::{AcquiredSlot, PoolSlot, SurfaceKey, SurfacePool};
pub use popup::{
    Anchor, ConstraintAdjustment, ConstraintSolution, Gravity, PopupGeometry, PopupRect, Positioner,
};
pub use protocols::{
    BackgroundEffect, BackgroundEffectAction, BackgroundEffectCapabilities, BackgroundEffectId,
    BackgroundEffectState, CaptureAction, CaptureBufferInfo, CaptureDamage, CaptureError,
    CaptureEvent, CaptureFrameInfo, CaptureId, CapturePhase, CaptureProtocol, CaptureRequest,
    CaptureState, CaptureTarget, GlobalShortcut, GlobalShortcutAction, GlobalShortcutError,
    GlobalShortcutId, GlobalShortcutPhase, GlobalShortcutSignal, GlobalShortcutsState,
    IdleInhibitAction, IdleInhibitState, IdleInhibitor, IdleInhibitorId, IdleMonitorAction,
    IdleMonitorState, IdleNotification, IdleNotificationId, IdlePhase, LockAction, LockError,
    LockSurfaceContent, LockSurfaceId, LockSurfaceSpec, LockSurfaceState, ResizeEdge, ScreenCorner,
    ScreenCornerSpec, ScreenCornerState, SessionLockPhase, SessionLockState, SessionProtocolAction,
    SessionProtocols, ShortcutInhibitAction, ShortcutInhibitError, ShortcutInhibitState,
    ShortcutInhibitor, ShortcutInhibitorId, ToplevelConfigure, ToplevelState, WindowControlAction,
    WindowControlError, WindowControlState,
};
pub use scale::{
    configured_size, logical_size, physical_size, xdg_configured_size, ScaleSnapshot, ScaleState,
};
pub use spec::{
    Anchors, ExclusiveZonePolicy, KeyboardInteractivity, Layer, Margins, NamespaceClass,
    ResolvedSpec, SpecError, SurfaceKind, WindowSpec,
};
pub use state::{
    Action, CompositorEvent, CompositorInputEvent, CompositorState, FocusTarget, GlobalInfo,
    KeyEvent, KeyState, OutputId, OutputInfo, PopupId, PopupPhase, PopupSpec, PopupState,
    StateConfig, StateError, SurfaceId, SurfacePhase, SurfaceState,
};
pub use x11::{
    AtomCache, ClientConfig, ConnectionPhase, DisplayHost, DisplayTarget, EwmhAtoms, Transport,
    WindowType, X11Action, X11Client, X11Error, X11ErrorPacket, X11Event, X11Geometry,
    X11InputEvent, X11InputState, X11KeyEvent, X11Output, X11PointerEvent, X11Session,
    X11SessionEvent, X11State, X11Window, X11WindowSpec,
};
pub use xkb::{
    keysym_from_name, KeyChord, KeyOutput, Keysym, Modifiers, XkbError, XkbKeymap, XkbState,
};
