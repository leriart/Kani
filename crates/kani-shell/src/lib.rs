//! Pure-Rust desktop shell API types, IO primitives and service models for Kani.
//!
//! This crate is the headless counterpart of Quickshell's shell-facing API.
//! It contains no Qt, Wayland, renderer or audio dependency: window models
//! compile to plain specs, IO and services are testable without a display,
//! session bus or audio server, and D-Bus adapter stubs are documented next
//! to the pure models they will drive.

pub mod register;
pub mod window;

pub use register::{register_engine_types, register_types};
pub use window::{
    Anchors, ExclusionMode, FloatingWindow, Gravity, KeyboardInteractivity, Layer, Margins,
    PanelWindow, PopupSpec, PopupWindow, Region, ShellModel, ShellRoot, VariantOption, Variants,
    WindowSpec,
};

pub mod io;
pub mod json;
pub mod media;
pub mod services;

pub use media::{
    MediaBackend, MediaCommand, MediaError, MediaFrame, MediaInfo, MediaSnapshot, PlaybackState,
    TestMediaBackend, VideoFrameSource,
};
