//! Headless Wayland session planner and multi-window manager for the
//! pure-Rust Kani engine.
//!
//! The crate depends only on [`kani_wayland`] and [`kani_shell`]: there is no
//! Qt, cxx, QML runtime, renderer or wgpu dependency.  Tests drive the session
//! through the pure `kani_wayland::EventLoop`; the live `WaylandClient` is
//! reachable only through the explicit [`WaylandAdapter::connect`] call.
//!
//! # Example (headless)
//!
//! ```
//! use kani_session::{kabuto_plan, KabutoConfig, ScreenInfo, Session};
//!
//! let screens = [ScreenInfo::new("DP-1", 1920, 1080, 1.0).primary()];
//! let plan = kabuto_plan(&screens, &KabutoConfig::default());
//! let mut session = Session::headless();
//! session.set_screens(screens);
//! session.apply_plan(&plan).unwrap();
//! assert_eq!(session.windows().count(), plan.len());
//! ```

pub mod adapter;
pub mod backend;
pub mod convert;
pub mod kabuto;
pub mod model;
pub mod session;

pub use adapter::{connect_wayland_session, WaylandAdapter};
pub use backend::{BackendError, WindowBackend};
pub use convert::{
    anchors_from_shell, anchors_to_shell, floating_to_wayland, keyboard_from_shell,
    keyboard_to_shell, layer_from_shell, layer_to_shell, margins_from_shell, margins_to_shell,
    panel_to_wayland, popup_position, popup_spec_from_shell, popup_window_to_wayland,
    shell_spec_from_wayland, wayland_spec_from_shell, window_config_from_floating,
    window_config_from_panel, window_config_from_wayland_spec,
};
pub use kabuto::{kabuto_plan, KabutoConfig};
pub use model::{
    compact_full_variants, expand_variant_plan, is_shell_chrome_namespace,
    layer_above_fullscreen, normalize_exclusive_zone, region_to_input_region,
    resolve_input_region, gravity_grows_left, gravity_grows_up, ScreenInfo, SessionPlan,
    VariantTemplate, WindowConfig, WindowKey, WindowRole,
};
pub use session::{
    panel_config, PopupRecord, PopupRequest, PresentationState, ScreenRemovalPolicy, Session,
    SessionDaemon, SessionError, SessionStats, WindowId, WindowRecord,
};
