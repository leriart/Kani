//! Real Wayland client built on `wayland-client`.
//!
//! [`WaylandClient::connect`] is the only entry point that opens the Wayland
//! socket.  Everything else in the crate (including all tests) works with the
//! pure state machine and never touches the live session.  Protocol dispatch
//! translates Wayland events into [`CompositorEvent`]s, feeds them to
//! [`CompositorState`] and executes the resulting [`Action`]s against the
//! bound proxies.

use std::collections::HashMap;
use std::ffi::CString;
use std::fmt;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, FromRawFd};
use std::time::Duration;

use wayland_client::backend::{ObjectId, WaylandError};
use wayland_client::globals::{
    registry_queue_init, BindError, GlobalError, GlobalList, GlobalListContents,
};
use wayland_client::protocol::{
    wl_buffer, wl_callback, wl_compositor, wl_data_device, wl_data_device_manager, wl_data_offer,
    wl_data_source, wl_keyboard, wl_output, wl_pointer, wl_region, wl_registry, wl_seat, wl_shm,
    wl_shm_pool, wl_surface, wl_touch,
};
use wayland_client::{
    event_created_child, ConnectError, Connection, Dispatch, DispatchError, EventQueue, Proxy,
    QueueHandle, WEnum,
};
use wayland_protocols::ext::background_effect::v1::client::{
    ext_background_effect_manager_v1, ext_background_effect_surface_v1,
};
use wayland_protocols::ext::foreign_toplevel_list::v1::client::{
    ext_foreign_toplevel_handle_v1, ext_foreign_toplevel_list_v1,
};
use wayland_protocols::ext::idle_notify::v1::client::{
    ext_idle_notification_v1, ext_idle_notifier_v1,
};
use wayland_protocols::ext::image_capture_source::v1::client::{
    ext_foreign_toplevel_image_capture_source_manager_v1, ext_image_capture_source_v1,
    ext_output_image_capture_source_manager_v1,
};
use wayland_protocols::ext::image_copy_capture::v1::client::{
    ext_image_copy_capture_frame_v1, ext_image_copy_capture_manager_v1,
    ext_image_copy_capture_session_v1,
};
use wayland_protocols::ext::session_lock::v1::client::{
    ext_session_lock_manager_v1, ext_session_lock_surface_v1, ext_session_lock_v1,
};
use wayland_protocols::ext::workspace::v1::client::{
    ext_workspace_group_handle_v1, ext_workspace_handle_v1, ext_workspace_manager_v1,
};
use wayland_protocols::wp::fractional_scale::v1::client::{
    wp_fractional_scale_manager_v1, wp_fractional_scale_v1,
};
use wayland_protocols::wp::idle_inhibit::zv1::client::{
    zwp_idle_inhibit_manager_v1, zwp_idle_inhibitor_v1,
};
use wayland_protocols::wp::keyboard_shortcuts_inhibit::zv1::client::{
    zwp_keyboard_shortcuts_inhibit_manager_v1, zwp_keyboard_shortcuts_inhibitor_v1,
};
use wayland_protocols::wp::primary_selection::zv1::client::{
    zwp_primary_selection_device_manager_v1, zwp_primary_selection_device_v1,
    zwp_primary_selection_offer_v1, zwp_primary_selection_source_v1,
};
use wayland_protocols::wp::text_input::zv3::client::{
    zwp_text_input_manager_v3, zwp_text_input_v3,
};
use wayland_protocols::wp::viewporter::client::{wp_viewport, wp_viewporter};
use wayland_protocols::xdg::shell::client::{
    xdg_popup, xdg_positioner, xdg_surface, xdg_toplevel, xdg_wm_base,
};
use wayland_protocols_wlr::layer_shell::v1::client::{zwlr_layer_shell_v1, zwlr_layer_surface_v1};
use wayland_protocols_wlr::screencopy::v1::client::{
    zwlr_screencopy_frame_v1, zwlr_screencopy_manager_v1,
};

use crate::clipboard::{
    ClipboardError, ClipboardEvent, ClipboardRequest, ClipboardState, DndAction, OfferId,
    SelectionKind, TransferId,
};
use crate::handle::SurfaceHandle;
use crate::ime::{
    AppliedTextEdit, ContentType as ImeContentType, InputMethodEvent, InputMethodRequest,
    InputMethodState, SurroundingText, TextChangeCause, TextInputEvent, TextInputRequest,
    TextInputState,
};
use crate::input::{InputRegion, Rect};
use crate::pointer::{AxisSource as InputAxisSource, PointerAxis, TouchEvent};
use crate::popup::{Anchor, ConstraintAdjustment, Gravity, Positioner};
use crate::protocols::{
    BackgroundEffectAction, BackgroundEffectCapabilities, BackgroundEffectId, CaptureAction,
    CaptureEvent, CaptureId, CaptureProtocol, CaptureTarget, IdleInhibitAction, IdleInhibitorId,
    IdleMonitorAction, IdleNotificationId, LockAction, LockError, LockSurfaceContent,
    LockSurfaceId, LockSurfaceSpec, SessionProtocolAction, SessionProtocols, ShortcutInhibitAction,
    ShortcutInhibitorId,
};
use crate::raw::{
    HyprlandGlobalShortcutV1, HyprlandGlobalShortcutsManagerV1, ZwpInputMethodKeyboardGrabV2,
    ZwpInputMethodManagerV2, ZwpInputMethodV2, ZwpInputPopupSurfaceV2,
};
use crate::scale::ScaleState;
use crate::spec::{Anchors, KeyboardInteractivity, Layer, ResolvedSpec, SurfaceKind, WindowSpec};
use crate::state::{
    Action, CompositorEvent, CompositorState, FocusTarget, KeyState, OutputId, PopupId, PopupSpec,
    StateConfig, StateError, SurfaceId,
};

/// Capabilities discovered on the connected compositor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SurfaceCapabilities {
    pub layer_shell: bool,
    pub xdg_shell: bool,
    pub fractional_scale: bool,
    pub viewporter: bool,
    pub shm: bool,
    pub seat: bool,
    pub outputs: usize,
    pub layer_shell_version: u32,
    pub data_device: bool,
    pub primary_selection: bool,
    pub text_input: bool,
    /// Live `zwp_input_method_manager_v2` bound (raw wire client in
    /// [`crate::raw`]; `wayland-protocols` 0.32 only ships v1).
    pub input_method: bool,
    /// Live `hyprland_global_shortcuts_manager_v1` bound (raw wire client;
    /// this is the transport Quickshell's `GlobalShortcut` uses and KWin
    /// 6.x supports). When neither this nor the portal is available the
    /// model-only fallback applies.
    pub global_shortcuts_hyprland: bool,
    /// Live `ext_foreign_toplevel_list_v1` bound (toplevel capture sources).
    pub foreign_toplevel_list: bool,
    pub session_lock: bool,
    pub screencopy: bool,
    pub image_copy_capture: bool,
    pub idle_inhibit: bool,
    pub idle_notify: bool,
    pub shortcuts_inhibit: bool,
    pub background_effect: bool,
    pub workspace: bool,
}

/// Snapshot of an ext-workspace group exposed by the compositor.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WorkspaceGroupInfo {
    pub id: u64,
    pub outputs: Vec<ObjectId>,
    pub workspaces: Vec<u64>,
    pub can_create_workspace: bool,
}

/// Snapshot of an ext-workspace workspace handle.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WorkspaceInfo {
    pub id: u64,
    pub name: String,
    pub coordinates: Vec<u8>,
    pub active: bool,
    pub urgent: bool,
    pub hidden: bool,
    pub group: Option<u64>,
}

/// Live ext-workspace state bound from the compositor.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WorkspaceState {
    pub groups: Vec<WorkspaceGroupInfo>,
    pub workspaces: Vec<WorkspaceInfo>,
}

impl WorkspaceState {
    pub fn workspace(&self, id: u64) -> Option<&WorkspaceInfo> {
        self.workspaces.iter().find(|workspace| workspace.id == id)
    }

    pub fn group(&self, id: u64) -> Option<&WorkspaceGroupInfo> {
        self.groups.iter().find(|group| group.id == id)
    }
}

/// Snapshot of a foreign toplevel handle (`ext_foreign_toplevel_handle_v1`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ForeignToplevelInfo {
    pub title: String,
    pub app_id: String,
    pub identifier: String,
    pub closed: bool,
}

/// Frame callback notification delivered to the renderer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FrameInfo {
    pub surface: SurfaceId,
    pub logical_size: (u32, u32),
    pub buffer_size: (u32, u32),
    pub scale: f32,
    pub fractional: bool,
}

/// Outcome of [`WaylandClient::poll_readable`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PollReadable {
    /// The timeout elapsed with no fd readable.
    TimedOut,
    /// The Wayland socket is readable; call `guard.read()` then dispatch.
    WaylandData,
    /// The extra wakeup fd fired.
    Wakeup,
}

/// Errors from the real Wayland client.
#[derive(Debug)]
pub enum ClientError {
    Connect(ConnectError),
    Global(GlobalError),
    Bind(BindError),
    Dispatch(DispatchError),
    Wayland(WaylandError),
    Model(StateError),
    MissingGlobal(&'static str),
    Io(io::Error),
    InvalidBufferSize(u32, u32),
    Clipboard(ClipboardError),
    Lock(LockError),
    Protocol(String),
}

impl fmt::Display for ClientError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ClientError::Connect(err) => write!(f, "could not connect to Wayland: {err}"),
            ClientError::Global(err) => write!(f, "global registry error: {err}"),
            ClientError::Bind(err) => write!(f, "could not bind global: {err}"),
            ClientError::Dispatch(err) => write!(f, "Wayland dispatch error: {err}"),
            ClientError::Wayland(err) => write!(f, "Wayland protocol error: {err}"),
            ClientError::Model(err) => write!(f, "invalid window state: {err}"),
            ClientError::MissingGlobal(name) => {
                write!(f, "compositor does not advertise required global {name}")
            }
            ClientError::Io(err) => write!(f, "shared memory buffer error: {err}"),
            ClientError::InvalidBufferSize(w, h) => {
                write!(f, "invalid shm buffer size {w}x{h}")
            }
            ClientError::Clipboard(err) => write!(f, "clipboard error: {err}"),
            ClientError::Lock(err) => write!(f, "session lock error: {err}"),
            ClientError::Protocol(message) => write!(f, "protocol error: {message}"),
        }
    }
}

impl std::error::Error for ClientError {}

impl From<ConnectError> for ClientError {
    fn from(err: ConnectError) -> Self {
        ClientError::Connect(err)
    }
}
impl From<GlobalError> for ClientError {
    fn from(err: GlobalError) -> Self {
        ClientError::Global(err)
    }
}
impl From<BindError> for ClientError {
    fn from(err: BindError) -> Self {
        ClientError::Bind(err)
    }
}
impl From<DispatchError> for ClientError {
    fn from(err: DispatchError) -> Self {
        ClientError::Dispatch(err)
    }
}
impl From<WaylandError> for ClientError {
    fn from(err: WaylandError) -> Self {
        ClientError::Wayland(err)
    }
}
impl From<StateError> for ClientError {
    fn from(err: StateError) -> Self {
        ClientError::Model(err)
    }
}
impl From<io::Error> for ClientError {
    fn from(err: io::Error) -> Self {
        ClientError::Io(err)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct OutputUdata(OutputId);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SurfaceRef {
    Surface(SurfaceId),
    Popup(PopupId),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LayerSurfaceUdata {
    surface: SurfaceId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CallbackUdata {
    surface: SurfaceId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum XdgSurfaceRef {
    Surface(SurfaceId),
    Popup(PopupId),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ToplevelUdata(SurfaceId);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PopupUdata(PopupId);

struct ShmBuffer {
    buffer: wl_buffer::WlBuffer,
    pool: wl_shm_pool::WlShmPool,
    width: u32,
    height: u32,
    _file: File,
}

impl ShmBuffer {
    fn destroy(self) {
        self.buffer.destroy();
        self.pool.destroy();
    }
}

impl LiveSurface {
    fn cloned_surface(&self) -> Option<wayland_client::protocol::wl_surface::WlSurface> {
        Some(self.wl_surface.clone())
    }
}

#[allow(dead_code)]
fn live_wl_surface(
    state: &ClientState,
    surface: SurfaceId,
) -> Option<wayland_client::protocol::wl_surface::WlSurface> {
    state.live.get(&surface).map(|live| live.wl_surface.clone())
}

struct LiveSurface {
    generation: u32,
    wl_surface: wl_surface::WlSurface,
    handle: SurfaceHandle,
    layer_surface: Option<zwlr_layer_surface_v1::ZwlrLayerSurfaceV1>,
    xdg_surface: Option<xdg_surface::XdgSurface>,
    xdg_toplevel: Option<xdg_toplevel::XdgToplevel>,
    fractional_scale: Option<wp_fractional_scale_v1::WpFractionalScaleV1>,
    viewport: Option<wp_viewport::WpViewport>,
    buffer: Option<ShmBuffer>,
    frame_callback: Option<wl_callback::WlCallback>,
    scale: ScaleState,
}

struct LivePopup {
    wl_surface: wl_surface::WlSurface,
    xdg_surface: xdg_surface::XdgSurface,
    xdg_popup: xdg_popup::XdgPopup,
    buffer: Option<ShmBuffer>,
    xdg_serial: Option<u32>,
    pending_configure: Option<(i32, i32, u32, u32)>,
    geometry: Option<(i32, i32, u32, u32)>,
    width: u32,
    height: u32,
    grabbed: bool,
    pending_grab: bool,
}

struct SeatRuntime {
    keyboard: Option<wl_keyboard::WlKeyboard>,
    pointer: Option<wl_pointer::WlPointer>,
    touch: Option<wl_touch::WlTouch>,
    name: Option<String>,
}

impl SeatRuntime {
    fn new() -> Self {
        Self {
            keyboard: None,
            pointer: None,
            touch: None,
            name: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DataSourceUdata(SelectionKind);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PrimarySourceUdata(SelectionKind);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LockSurfaceUdata(LockSurfaceId);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct IdleNotificationUdata(IdleNotificationId);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ShortcutInhibitorUdata(ShortcutInhibitorId);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CaptureUdata(CaptureId);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CaptureSessionUdata(CaptureId);

#[derive(Debug, Clone)]
enum OfferProxy {
    Data(wl_data_offer::WlDataOffer),
    Primary(zwp_primary_selection_offer_v1::ZwpPrimarySelectionOfferV1),
}

struct PendingTransfer {
    transfer: TransferId,
    selection: Option<SelectionKind>,
    file: File,
    eof: bool,
}

struct LiveLockSurface {
    wl_surface: wl_surface::WlSurface,
    lock_surface: ext_session_lock_surface_v1::ExtSessionLockSurfaceV1,
    buffer: Option<ShmBuffer>,
}

struct LiveCaptureFrame {
    #[allow(dead_code)]
    protocol: CaptureProtocol,
    wlr_frame: Option<zwlr_screencopy_frame_v1::ZwlrScreencopyFrameV1>,
    ext_source: Option<ext_image_capture_source_v1::ExtImageCaptureSourceV1>,
    ext_session: Option<ext_image_copy_capture_session_v1::ExtImageCopyCaptureSessionV1>,
    ext_frame: Option<ext_image_copy_capture_frame_v1::ExtImageCopyCaptureFrameV1>,
    buffer: Option<ShmBuffer>,
    width: u32,
    height: u32,
    format: u32,
    session_buffer_size: Option<(u32, u32)>,
    session_format: u32,
    ext_frame_created_or_capture: bool,
    wlr_copy_sent: bool,
}

impl LiveCaptureFrame {
    fn new(protocol: CaptureProtocol) -> Self {
        Self {
            protocol,
            wlr_frame: None,
            ext_source: None,
            ext_session: None,
            ext_frame: None,
            buffer: None,
            width: 0,
            height: 0,
            format: 0,
            session_buffer_size: None,
            session_format: 0,
            ext_frame_created_or_capture: false,
            wlr_copy_sent: false,
        }
    }
}

struct ClientState {
    model: CompositorState,
    compositor: Option<wl_compositor::WlCompositor>,
    shm: Option<wl_shm::WlShm>,
    shm_formats: Vec<wl_shm::Format>,
    layer_shell: Option<zwlr_layer_shell_v1::ZwlrLayerShellV1>,
    layer_shell_version: u32,
    xdg_wm_base: Option<xdg_wm_base::XdgWmBase>,
    fractional_manager: Option<wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1>,
    viewporter: Option<wp_viewporter::WpViewporter>,
    outputs: HashMap<u32, OutputId>,
    output_proxies: HashMap<OutputId, wl_output::WlOutput>,
    output_by_object: HashMap<ObjectId, OutputId>,
    seats: HashMap<ObjectId, SeatRuntime>,
    seat_proxies: HashMap<ObjectId, wl_seat::WlSeat>,
    primary_seat: Option<wl_seat::WlSeat>,
    live: HashMap<SurfaceId, LiveSurface>,
    popups: HashMap<PopupId, LivePopup>,
    wl_targets: HashMap<ObjectId, FocusTarget>,
    last_input_serial: u32,
    pending_redraws: Vec<FrameInfo>,
    axis_source: InputAxisSource,
    axis_discrete: [Option<i32>; 2],
    last_touch_time: u32,

    // Session/security protocols and live client bindings.
    protocols: SessionProtocols,
    next_offer_id: u64,
    offer_proxies: HashMap<OfferId, OfferProxy>,
    offer_objects: HashMap<ObjectId, OfferId>,
    offer_kinds: HashMap<OfferId, SelectionKind>,
    data_device_manager: Option<wl_data_device_manager::WlDataDeviceManager>,
    data_device: Option<wl_data_device::WlDataDevice>,
    data_source: Option<(SelectionKind, wl_data_source::WlDataSource)>,
    primary_manager: Option<
        zwp_primary_selection_device_manager_v1::ZwpPrimarySelectionDeviceManagerV1,
    >,
    primary_device: Option<zwp_primary_selection_device_v1::ZwpPrimarySelectionDeviceV1>,
    primary_source: Option<(
        SelectionKind,
        zwp_primary_selection_source_v1::ZwpPrimarySelectionSourceV1,
    )>,
    text_input_manager: Option<zwp_text_input_manager_v3::ZwpTextInputManagerV3>,
    text_input: Option<zwp_text_input_v3::ZwpTextInputV3>,
    session_lock_manager: Option<ext_session_lock_manager_v1::ExtSessionLockManagerV1>,
    session_lock: Option<ext_session_lock_v1::ExtSessionLockV1>,
    session_lock_acked: bool,
    lock_surfaces: HashMap<LockSurfaceId, LiveLockSurface>,
    idle_inhibit_manager: Option<zwp_idle_inhibit_manager_v1::ZwpIdleInhibitManagerV1>,
    idle_inhibitors: HashMap<IdleInhibitorId, zwp_idle_inhibitor_v1::ZwpIdleInhibitorV1>,
    idle_notifier: Option<ext_idle_notifier_v1::ExtIdleNotifierV1>,
    idle_notifications: HashMap<IdleNotificationId, ext_idle_notification_v1::ExtIdleNotificationV1>,
    shortcut_inhibit_manager:
        Option<zwp_keyboard_shortcuts_inhibit_manager_v1::ZwpKeyboardShortcutsInhibitManagerV1>,
    shortcut_inhibitors:
        HashMap<ShortcutInhibitorId, zwp_keyboard_shortcuts_inhibitor_v1::ZwpKeyboardShortcutsInhibitorV1>,
    background_effect_manager:
        Option<ext_background_effect_manager_v1::ExtBackgroundEffectManagerV1>,
    background_effects:
        HashMap<BackgroundEffectId, ext_background_effect_surface_v1::ExtBackgroundEffectSurfaceV1>,
    screencopy_manager: Option<zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1>,
    image_copy_manager:
        Option<ext_image_copy_capture_manager_v1::ExtImageCopyCaptureManagerV1>,
    image_source_manager:
        Option<ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1>,
    capture_live: HashMap<CaptureId, LiveCaptureFrame>,
    capture_notifications: Vec<CaptureAction>,
    pending_transfers: Vec<PendingTransfer>,
    pending_text_edits: Vec<AppliedTextEdit>,
    pending_input_method_requests: Vec<InputMethodRequest>,
    pending_clipboard_changes: Vec<SelectionKind>,
    input_method_manager: Option<ZwpInputMethodManagerV2>,
    input_method: Option<ZwpInputMethodV2>,
    input_method_grab: Option<ZwpInputMethodKeyboardGrabV2>,
    input_method_popup: Option<ZwpInputPopupSurfaceV2>,
    input_method_popup_rect: Option<(i32, i32, i32, i32)>,
    input_method_done_count: u32,
    /// `wl_surface` currently wrapped as the IME popup (host supplies via
    /// live surface map; `None` until a popup surface is bound).
    input_popup_surface: Option<SurfaceId>,
    pending_grab_keys: Vec<crate::raw::ZwpInputMethodKeyboardGrabV2Event>,
    hyprland_shortcuts_manager: Option<HyprlandGlobalShortcutsManagerV1>,
    hyprland_shortcut_proxies:
        HashMap<crate::protocols::GlobalShortcutId, HyprlandGlobalShortcutV1>,
    /// Model global-shortcut ids with no live Hyprland proxy (portal/model fallback).
    global_shortcut_fallback_ids: Vec<crate::protocols::GlobalShortcutId>,
    foreign_toplevel_manager: Option<ext_foreign_toplevel_list_v1::ExtForeignToplevelListV1>,
    foreign_toplevel_source_manager:
        Option<ext_foreign_toplevel_image_capture_source_manager_v1::ExtForeignToplevelImageCaptureSourceManagerV1>,
    foreign_toplevel_handles:
        HashMap<ObjectId, ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1>,
    foreign_toplevel_info: HashMap<ObjectId, ForeignToplevelInfo>,
    workspace_manager: Option<ext_workspace_manager_v1::ExtWorkspaceManagerV1>,
    workspace_groups: HashMap<ObjectId, u64>,
    workspace_handles: HashMap<ObjectId, u64>,
    group_proxies: HashMap<u64, ext_workspace_group_handle_v1::ExtWorkspaceGroupHandleV1>,
    workspace_proxies: HashMap<u64, ext_workspace_handle_v1::ExtWorkspaceHandleV1>,
    workspaces: WorkspaceState,
    next_workspace_id: u64,
    next_group_id: u64,
}

impl ClientState {
    #[cfg(test)]
    fn new() -> Self {
        Self::with_config(StateConfig::default())
    }

    fn with_config(config: StateConfig) -> Self {
        Self {
            model: CompositorState::new(config),
            compositor: None,
            shm: None,
            shm_formats: Vec::new(),
            layer_shell: None,
            layer_shell_version: 0,
            xdg_wm_base: None,
            fractional_manager: None,
            viewporter: None,
            outputs: HashMap::new(),
            output_proxies: HashMap::new(),
            output_by_object: HashMap::new(),
            seats: HashMap::new(),
            seat_proxies: HashMap::new(),
            primary_seat: None,
            live: HashMap::new(),
            popups: HashMap::new(),
            wl_targets: HashMap::new(),
            last_input_serial: 0,
            pending_redraws: Vec::new(),
            axis_source: InputAxisSource::Wheel,
            axis_discrete: [None, None],
            last_touch_time: 0,
            protocols: SessionProtocols::new(),
            next_offer_id: 1,
            offer_proxies: HashMap::new(),
            offer_objects: HashMap::new(),
            offer_kinds: HashMap::new(),
            data_device_manager: None,
            data_device: None,
            data_source: None,
            primary_manager: None,
            primary_device: None,
            primary_source: None,
            text_input_manager: None,
            text_input: None,
            session_lock_manager: None,
            session_lock: None,
            session_lock_acked: false,
            lock_surfaces: HashMap::new(),
            idle_inhibit_manager: None,
            idle_inhibitors: HashMap::new(),
            idle_notifier: None,
            idle_notifications: HashMap::new(),
            shortcut_inhibit_manager: None,
            shortcut_inhibitors: HashMap::new(),
            background_effect_manager: None,
            background_effects: HashMap::new(),
            screencopy_manager: None,
            image_copy_manager: None,
            image_source_manager: None,
            capture_live: HashMap::new(),
            capture_notifications: Vec::new(),
            pending_transfers: Vec::new(),
            pending_text_edits: Vec::new(),
            pending_input_method_requests: Vec::new(),
            pending_clipboard_changes: Vec::new(),
            input_method_manager: None,
            input_method: None,
            input_method_grab: None,
            input_method_popup: None,
            input_method_popup_rect: None,
            input_method_done_count: 0,
            input_popup_surface: None,
            pending_grab_keys: Vec::new(),
            hyprland_shortcuts_manager: None,
            hyprland_shortcut_proxies: HashMap::new(),
            global_shortcut_fallback_ids: Vec::new(),
            foreign_toplevel_manager: None,
            foreign_toplevel_source_manager: None,
            foreign_toplevel_handles: HashMap::new(),
            foreign_toplevel_info: HashMap::new(),
            workspace_manager: None,
            workspace_groups: HashMap::new(),
            workspace_handles: HashMap::new(),
            group_proxies: HashMap::new(),
            workspace_proxies: HashMap::new(),
            workspaces: WorkspaceState::default(),
            next_workspace_id: 1,
            next_group_id: 1,
        }
    }

    fn bind_output(
        &mut self,
        registry: &wl_registry::WlRegistry,
        name: u32,
        version: u32,
        qh: &QueueHandle<ClientState>,
    ) {
        let output = self.model.new_output_id();
        let proxy = registry.bind::<wl_output::WlOutput, _, _>(
            name,
            version.min(4).max(1),
            qh,
            OutputUdata(output),
        );
        self.model
            .handle_event(CompositorEvent::OutputAdded { output });
        self.outputs.insert(name, output);
        self.output_by_object.insert(proxy.id(), output);
        self.output_proxies.insert(output, proxy);
    }

    fn bind_seat(
        &mut self,
        registry: &wl_registry::WlRegistry,
        name: u32,
        version: u32,
        qh: &QueueHandle<ClientState>,
    ) {
        let proxy = registry.bind::<wl_seat::WlSeat, _, _>(name, version.min(4).max(1), qh, ());
        if self.primary_seat.is_none() {
            self.primary_seat = Some(proxy.clone());
        }
        self.seat_proxies.insert(proxy.id(), proxy.clone());
        self.seats.insert(proxy.id(), SeatRuntime::new());
        self.ensure_seat_protocols(qh);
    }

    fn bind_initial(
        &mut self,
        globals: &GlobalList,
        qh: &QueueHandle<ClientState>,
    ) -> Result<(), ClientError> {
        for global in globals.contents().clone_list() {
            match global.interface.as_str() {
                "wl_compositor" => {
                    self.compositor =
                        Some(globals.bind::<wl_compositor::WlCompositor, ClientState, _>(
                            qh,
                            1..=4,
                            (),
                        )?);
                }
                "wl_shm" => {
                    self.shm =
                        Some(globals.bind::<wl_shm::WlShm, ClientState, _>(qh, 1..=1, ())?);
                }
                "zwlr_layer_shell_v1" => {
                    let version = global.version.min(4).max(1);
                    let shell = globals
                        .registry()
                        .bind::<zwlr_layer_shell_v1::ZwlrLayerShellV1, _, _>(
                            global.name,
                            version,
                            qh,
                            (),
                        );
                    self.layer_shell = Some(shell);
                    self.layer_shell_version = version;
                }
                "xdg_wm_base" => {
                    self.xdg_wm_base = Some(
                        globals.bind::<xdg_wm_base::XdgWmBase, ClientState, _>(qh, 1..=6, ())?,
                    );
                }
                "wp_fractional_scale_manager_v1" => {
                    self.fractional_manager = Some(globals.bind::<
                        wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
                        ClientState,
                        _,
                    >(qh, 1..=1, ())?);
                }
                "wp_viewporter" => {
                    self.viewporter =
                        Some(globals.bind::<wp_viewporter::WpViewporter, ClientState, _>(
                            qh,
                            1..=1,
                            (),
                        )?);
                }
                "wl_output" => {
                    self.bind_output(globals.registry(), global.name, global.version, qh);
                }
                "wl_seat" => {
                    self.bind_seat(globals.registry(), global.name, global.version, qh);
                }
                "wl_data_device_manager" => {
                    self.data_device_manager = Some(
                        globals
                            .bind::<wl_data_device_manager::WlDataDeviceManager, ClientState, _>(
                                qh,
                                1..=3,
                                (),
                            )?,
                    );
                }
                "zwp_primary_selection_device_manager_v1" => {
                    self.primary_manager = Some(globals.bind::<
                        zwp_primary_selection_device_manager_v1::ZwpPrimarySelectionDeviceManagerV1,
                        ClientState,
                        _,
                    >(qh, 1..=1, ())?);
                }
                "zwp_text_input_manager_v3" => {
                    self.text_input_manager = Some(globals.bind::<
                        zwp_text_input_manager_v3::ZwpTextInputManagerV3,
                        ClientState,
                        _,
                    >(qh, 1..=1, ())?);
                }
                "ext_session_lock_manager_v1" => {
                    self.session_lock_manager = Some(globals.bind::<
                        ext_session_lock_manager_v1::ExtSessionLockManagerV1,
                        ClientState,
                        _,
                    >(qh, 1..=1, ())?);
                }
                "zwp_idle_inhibit_manager_v1" => {
                    self.idle_inhibit_manager = Some(globals.bind::<
                        zwp_idle_inhibit_manager_v1::ZwpIdleInhibitManagerV1,
                        ClientState,
                        _,
                    >(qh, 1..=1, ())?);
                }
                "ext_idle_notifier_v1" => {
                    let version = global.version.min(2).max(1);
                    let notifier = globals
                        .registry()
                        .bind::<ext_idle_notifier_v1::ExtIdleNotifierV1, _, _>(
                            global.name,
                            version,
                            qh,
                            (),
                        );
                    self.idle_notifier = Some(notifier);
                }
                "zwp_keyboard_shortcuts_inhibit_manager_v1" => {
                    self.shortcut_inhibit_manager = Some(globals.bind::<
                        zwp_keyboard_shortcuts_inhibit_manager_v1::ZwpKeyboardShortcutsInhibitManagerV1,
                        ClientState,
                        _,
                    >(qh, 1..=1, ())?);
                }
                "ext_background_effect_manager_v1" => {
                    self.background_effect_manager = Some(globals.bind::<
                        ext_background_effect_manager_v1::ExtBackgroundEffectManagerV1,
                        ClientState,
                        _,
                    >(qh, 1..=1, ())?);
                }
                "zwlr_screencopy_manager_v1" => {
                    let version = global.version.min(3).max(1);
                    let manager = globals
                        .registry()
                        .bind::<zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1, _, _>(
                        global.name,
                        version,
                        qh,
                        (),
                    );
                    self.screencopy_manager = Some(manager);
                }
                "ext_image_copy_capture_manager_v1" => {
                    self.image_copy_manager = Some(globals.bind::<
                        ext_image_copy_capture_manager_v1::ExtImageCopyCaptureManagerV1,
                        ClientState,
                        _,
                    >(qh, 1..=1, ())?);
                }
                "ext_output_image_capture_source_manager_v1" => {
                    self.image_source_manager = Some(globals.bind::<
                        ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1,
                        ClientState,
                        _,
                    >(qh, 1..=1, ())?);
                }
                "zwp_input_method_manager_v2" => {
                    // Raw wire client (not in wayland-protocols 0.32). Bind via
                    // the registry directly with our hand-written Interface.
                    let version = global.version.min(1).max(1);
                    let manager = globals.registry().bind::<ZwpInputMethodManagerV2, _, _>(
                        global.name,
                        version,
                        qh,
                        (),
                    );
                    self.input_method_manager = Some(manager);
                    self.ensure_input_method(qh);
                }
                "hyprland_global_shortcuts_manager_v1" => {
                    let version = global.version.min(1).max(1);
                    let manager = globals
                        .registry()
                        .bind::<HyprlandGlobalShortcutsManagerV1, _, _>(
                            global.name,
                            version,
                            qh,
                            (),
                        );
                    self.hyprland_shortcuts_manager = Some(manager);
                }
                "ext_foreign_toplevel_list_v1" => {
                    self.foreign_toplevel_manager = Some(globals.bind::<
                        ext_foreign_toplevel_list_v1::ExtForeignToplevelListV1,
                        ClientState,
                        _,
                    >(qh, 1..=1, ())?);
                }
                "ext_foreign_toplevel_image_capture_source_manager_v1" => {
                    self.foreign_toplevel_source_manager = Some(globals.bind::<
                        ext_foreign_toplevel_image_capture_source_manager_v1::ExtForeignToplevelImageCaptureSourceManagerV1,
                        ClientState,
                        _,
                    >(qh, 1..=1, ())?);
                }
                "ext_workspace_manager_v1" => {
                    self.workspace_manager = Some(globals.bind::<
                        ext_workspace_manager_v1::ExtWorkspaceManagerV1,
                        ClientState,
                        _,
                    >(qh, 1..=1, ())?);
                }
                _ => {}
            }
        }
        if self.compositor.is_none() {
            return Err(ClientError::MissingGlobal("wl_compositor"));
        }
        if self.shm.is_none() {
            return Err(ClientError::MissingGlobal("wl_shm"));
        }
        self.ensure_seat_protocols(qh);
        Ok(())
    }

    fn ensure_seat_protocols(&mut self, qh: &QueueHandle<ClientState>) {
        let Some(seat) = self.primary_seat.clone() else {
            return;
        };
        if self.data_device.is_none() {
            if let Some(manager) = self.data_device_manager.clone() {
                self.data_device = Some(manager.get_data_device(&seat, qh, ()));
            }
        }
        if self.primary_device.is_none() {
            if let Some(manager) = self.primary_manager.clone() {
                self.primary_device = Some(manager.get_device(&seat, qh, ()));
            }
        }
        if self.text_input.is_none() {
            if let Some(manager) = self.text_input_manager.clone() {
                self.text_input = Some(manager.get_text_input(&seat, qh, ()));
            }
        }
        self.ensure_input_method(qh);
    }

    /// Create the per-seat `zwp_input_method_v2` object when the manager is
    /// bound and no input method exists yet. Re-created after `unavailable`
    /// cleanup or seat loss.
    fn ensure_input_method(&mut self, qh: &QueueHandle<ClientState>) {
        if self.input_method.is_some() {
            return;
        }
        let Some(manager) = self.input_method_manager.clone() else {
            return;
        };
        let Some(seat) = self.primary_seat.clone() else {
            return;
        };
        self.input_method = Some(manager.get_input_method(&seat, qh, ()));
        self.input_method_done_count = 0;
    }

    /// Tear down live input-method objects (destroy/unavailable/seat removal).
    /// The model state is reset so stale preedit/serials cannot leak into the
    /// next activation.
    fn teardown_input_method(&mut self) {
        if let Some(grab) = self.input_method_grab.take() {
            grab.release();
        }
        if let Some(popup) = self.input_method_popup.take() {
            popup.destroy();
        }
        if let Some(method) = self.input_method.take() {
            method.destroy();
        }
        self.input_method_popup_rect = None;
        self.input_method_done_count = 0;
        self.model.input_method_mut().reset();
    }

    fn allocate_offer_id(&mut self) -> OfferId {
        let id = OfferId(self.next_offer_id);
        self.next_offer_id += 1;
        id
    }

    fn offer_for_object(
        &mut self,
        object_id: ObjectId,
        selection: SelectionKind,
        proxy: OfferProxy,
    ) -> OfferId {
        if let Some(id) = self.offer_objects.get(&object_id).copied() {
            self.offer_proxies.entry(id).or_insert(proxy);
            return id;
        }
        let id = self.allocate_offer_id();
        self.offer_objects.insert(object_id, id);
        self.offer_kinds.insert(id, selection);
        self.offer_proxies.insert(id, proxy);
        id
    }

    fn capabilities(&self) -> SurfaceCapabilities {
        SurfaceCapabilities {
            layer_shell: self.layer_shell.is_some(),
            xdg_shell: self.xdg_wm_base.is_some(),
            fractional_scale: self.fractional_manager.is_some(),
            viewporter: self.viewporter.is_some(),
            shm: self.shm.is_some(),
            seat: self.primary_seat.is_some(),
            outputs: self.outputs.len(),
            layer_shell_version: self.layer_shell_version,
            data_device: self.data_device_manager.is_some(),
            primary_selection: self.primary_manager.is_some(),
            text_input: self.text_input_manager.is_some(),
            input_method: self.input_method_manager.is_some(),
            global_shortcuts_hyprland: self.hyprland_shortcuts_manager.is_some(),
            foreign_toplevel_list: self.foreign_toplevel_manager.is_some(),
            session_lock: self.session_lock_manager.is_some(),
            screencopy: self.screencopy_manager.is_some(),
            image_copy_capture: self.image_copy_manager.is_some(),
            idle_inhibit: self.idle_inhibit_manager.is_some(),
            idle_notify: self.idle_notifier.is_some(),
            shortcuts_inhibit: self.shortcut_inhibit_manager.is_some(),
            background_effect: self.background_effect_manager.is_some(),
            workspace: self.workspace_manager.is_some(),
        }
    }

    fn resolve_target(&self, surface: &wl_surface::WlSurface) -> Option<FocusTarget> {
        self.wl_targets.get(&surface.id()).copied()
    }

    fn on_popup_surface_configure(&mut self, popup: PopupId, serial: u32) {
        let pending = {
            let Some(live) = self.popups.get_mut(&popup) else {
                return;
            };
            if let Some(geometry) = live.pending_configure.take() {
                Some(geometry)
            } else {
                live.xdg_serial = Some(serial);
                None
            }
        };
        if let Some((x, y, width, height)) = pending {
            self.model.handle_event(CompositorEvent::PopupConfigure {
                popup,
                serial,
                x,
                y,
                width,
                height,
            });
        }
    }

    fn on_popup_configure(&mut self, popup: PopupId, x: i32, y: i32, width: u32, height: u32) {
        let serial = {
            let Some(live) = self.popups.get_mut(&popup) else {
                return;
            };
            live.geometry = Some((x, y, width, height));
            if let Some(serial) = live.xdg_serial.take() {
                Some(serial)
            } else {
                live.pending_configure = Some((x, y, width, height));
                None
            }
        };
        if let Some(serial) = serial {
            self.model.handle_event(CompositorEvent::PopupConfigure {
                popup,
                serial,
                x,
                y,
                width,
                height,
            });
        }
    }

    fn retry_pending_grabs(&mut self) {
        let Some(seat) = self.primary_seat.clone() else {
            return;
        };
        if self.last_input_serial == 0 {
            return;
        }
        let serial = self.last_input_serial;
        for popup in self.popups.values_mut() {
            if popup.pending_grab && !popup.grabbed {
                popup.xdg_popup.grab(&seat, serial);
                popup.grabbed = true;
                popup.pending_grab = false;
            }
        }
    }
}

/// Real Wayland client.
///
/// Construction only happens through [`WaylandClient::connect`]; creating or
/// using the headless [`crate::EventLoop`] never opens a Wayland connection.
pub struct WaylandClient {
    conn: Connection,
    event_queue: EventQueue<ClientState>,
    qh: QueueHandle<ClientState>,
    state: ClientState,
}

impl fmt::Debug for WaylandClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WaylandClient")
            .field("capabilities", &self.state.capabilities())
            .field(
                "active_surfaces",
                &self.state.model.active_surfaces().count(),
            )
            .finish()
    }
}

impl WaylandClient {
    /// Connect to the compositor advertised by `WAYLAND_DISPLAY`.
    ///
    /// This is the only function in the crate that touches the live Wayland
    /// session and must never be called from tests.  It performs the initial
    /// `wl_registry` roundtrip, binds the required globals and one more
    /// roundtrip so output/seat/shm metadata is populated before returning.
    pub fn connect() -> Result<Self, ClientError> {
        Self::connect_with_config(StateConfig::default())
    }

    /// Live connection with explicit state configuration (for example
    /// `shm_fallback: false` when a wgpu/Vulkan renderer owns the surfaces).
    pub fn connect_with_config(config: StateConfig) -> Result<Self, ClientError> {
        let conn = Connection::connect_to_env()?;
        let (globals, mut event_queue) = registry_queue_init::<ClientState>(&conn)?;
        let qh = event_queue.handle();
        let mut state = ClientState::with_config(config);
        state.bind_initial(&globals, &qh)?;
        event_queue.roundtrip(&mut state)?;
        let mut client = Self {
            conn,
            event_queue,
            qh,
            state,
        };
        client.apply_actions()?;
        Ok(client)
    }

    pub fn state(&self) -> &CompositorState {
        &self.state.model
    }

    /// Mutable access to the pure compositor state (used by the host to drain
    /// queued input events and for synthetic test injection).
    pub fn state_mut(&mut self) -> &mut CompositorState {
        &mut self.state.model
    }

    pub fn capabilities(&self) -> SurfaceCapabilities {
        self.state.capabilities()
    }

    /// Shared memory formats advertised by the compositor.
    pub fn shm_formats(&self) -> &[wl_shm::Format] {
        &self.state.shm_formats
    }

    /// Session/security protocol state models owned by this client.
    pub fn session_protocols(&self) -> &SessionProtocols {
        &self.state.protocols
    }

    pub fn clipboard(&self) -> &ClipboardState {
        self.state.model.clipboard()
    }

    pub fn text_input(&self) -> &TextInputState {
        self.state.model.text_input()
    }

    pub fn input_method(&self) -> &InputMethodState {
        self.state.model.input_method()
    }

    pub fn workspaces(&self) -> &WorkspaceState {
        &self.state.workspaces
    }

    /// Copy text to the live clipboard selection.
    pub fn copy_text(&mut self, text: impl Into<String>) -> Result<(), ClientError> {
        self.state
            .model
            .copy_to_clipboard(text, now_ms())
            .map_err(ClientError::Clipboard)?;
        self.apply_actions()?;
        self.flush()?;
        Ok(())
    }

    /// Claim the primary selection with `text`.
    pub fn set_primary_selection(&mut self, text: impl Into<String>) -> Result<(), ClientError> {
        self.state
            .model
            .set_primary_selection(text, now_ms())
            .map_err(ClientError::Clipboard)?;
        self.apply_actions()?;
        self.flush()?;
        Ok(())
    }

    /// Clear a clipboard or primary selection.
    pub fn clear_clipboard_selection(&mut self, selection: SelectionKind) {
        self.state.model.clear_clipboard_selection(selection);
        let _ = self.apply_actions();
        let _ = self.flush();
    }

    /// Best cached text for a selection.
    pub fn paste_text(&self, selection: SelectionKind) -> Option<String> {
        self.state.model.clipboard().paste_text(selection)
    }

    /// Request the compositor to send the best remote selection MIME type.
    pub fn receive_clipboard(
        &mut self,
        selection: SelectionKind,
        preferred: &[&str],
    ) -> Result<Option<(String, TransferId)>, ClientError> {
        let result = self
            .state
            .model
            .clipboard_mut()
            .receive_best(selection, preferred)
            .map_err(ClientError::Clipboard)?;
        self.state.model.drain_clipboard_requests();
        self.apply_actions()?;
        self.flush()?;
        Ok(result)
    }

    /// Drain non-blocking clipboard pipe transfers.  Returns the selections
    /// whose transfer completed in this pass.
    pub fn pump_clipboard_transfers(&mut self) -> Result<Vec<SelectionKind>, ClientError> {
        let mut completed = Vec::new();
        let mut pending = std::mem::take(&mut self.state.pending_transfers);
        let mut keep = Vec::new();
        for mut pending_transfer in pending.drain(..) {
            let mut buf = [0u8; 8192];
            let mut eof = pending_transfer.eof;
            loop {
                match pending_transfer.file.read(&mut buf) {
                    Ok(0) => {
                        eof = true;
                        break;
                    }
                    Ok(n) => {
                        let _ = self
                            .state
                            .model
                            .clipboard_mut()
                            .push_chunk(pending_transfer.transfer, &buf[..n]);
                    }
                    Err(err) if err.kind() == io::ErrorKind::WouldBlock => break,
                    Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
                    Err(_) => {
                        eof = true;
                        break;
                    }
                }
            }
            if eof {
                if self
                    .state
                    .model
                    .clipboard_mut()
                    .finish_transfer(pending_transfer.transfer)
                    .is_ok()
                {
                    if let Some(selection) = pending_transfer.selection {
                        completed.push(selection);
                        self.state.pending_clipboard_changes.push(selection);
                    }
                }
            } else {
                pending_transfer.eof = false;
                keep.push(pending_transfer);
            }
        }
        self.state.pending_transfers = keep;
        self.state.model.drain_clipboard_requests();
        self.apply_actions()?;
        Ok(completed)
    }

    /// Drain text-input edits delivered by the compositor.
    pub fn take_text_input_edits(&mut self) -> Vec<AppliedTextEdit> {
        std::mem::take(&mut self.state.pending_text_edits)
    }

    /// Drain input-method requests queued by model calls when no live
    /// `zwp_input_method_v2` global is available.
    pub fn take_input_method_requests(&mut self) -> Vec<InputMethodRequest> {
        std::mem::take(&mut self.state.pending_input_method_requests)
    }

    /// Drain clipboard selection change notifications.
    pub fn take_clipboard_changes(&mut self) -> Vec<SelectionKind> {
        std::mem::take(&mut self.state.pending_clipboard_changes)
    }

    /// Clear the model clipboard history (live compositors keep history
    /// client-side; this drops the cached entries immediately).
    pub fn clear_clipboard_history(&mut self) {
        self.state.model.clipboard_mut().clear_history();
    }

    /// Cancel every in-flight clipboard transfer and close its pipe FD.
    pub fn cancel_pending_transfers(&mut self) {
        let pending = std::mem::take(&mut self.state.pending_transfers);
        for pending_transfer in pending {
            self.state
                .model
                .clipboard_mut()
                .cancel_transfer(pending_transfer.transfer);
            drop(pending_transfer.file);
        }
    }

    /// Drain capture completion/failure notifications.
    pub fn take_capture_notifications(&mut self) -> Vec<CaptureAction> {
        std::mem::take(&mut self.state.capture_notifications)
    }

    pub fn enable_text_input(&mut self, surface: SurfaceId) -> Result<(), ClientError> {
        self.state.model.enable_text_input(surface);
        self.apply_actions()?;
        self.flush()?;
        Ok(())
    }

    pub fn disable_text_input(&mut self) -> Result<(), ClientError> {
        self.state.model.disable_text_input();
        self.apply_actions()?;
        self.flush()?;
        Ok(())
    }

    pub fn set_text_input_surrounding_text(
        &mut self,
        text: impl Into<String>,
        cursor: u32,
        anchor: u32,
    ) -> Result<(), ClientError> {
        self.state
            .model
            .text_input_mut()
            .set_surrounding_text(text, cursor, anchor);
        self.state.model.drain_text_input_requests();
        self.apply_actions()?;
        self.flush()?;
        Ok(())
    }

    pub fn set_text_input_content_type(
        &mut self,
        hint: u32,
        purpose: u32,
    ) -> Result<(), ClientError> {
        self.state
            .model
            .text_input_mut()
            .set_content_type(hint, purpose);
        self.state.model.drain_text_input_requests();
        self.apply_actions()?;
        self.flush()?;
        Ok(())
    }

    pub fn set_text_input_cursor_rectangle(&mut self, rect: Rect) -> Result<(), ClientError> {
        self.state.model.set_text_input_cursor_rectangle(rect);
        self.apply_actions()?;
        self.flush()?;
        Ok(())
    }

    pub fn commit_text_input(&mut self) -> Result<(), ClientError> {
        self.state.model.commit_text_input();
        self.apply_actions()?;
        self.flush()?;
        Ok(())
    }

    /// Request ext-session-lock and return the synthetic lock serial used by
    /// the model (`ext_session_lock_v1.locked` has no wire serial).
    pub fn lock_session(&mut self) -> Result<u32, ClientError> {
        let serial = self.state.last_input_serial.max(1);
        self.state
            .protocols
            .lock
            .lock(serial)
            .map_err(ClientError::Lock)?;
        self.apply_actions()?;
        self.apply_actions()?;
        self.flush()?;
        Ok(serial)
    }

    pub fn create_lock_surface(
        &mut self,
        spec: LockSurfaceSpec,
    ) -> Result<LockSurfaceId, ClientError> {
        let id = self
            .state
            .protocols
            .lock
            .create_surface(spec)
            .map_err(ClientError::Lock)?;
        self.apply_actions()?;
        self.flush()?;
        Ok(id)
    }

    pub fn unlock_session(&mut self) -> Result<(), ClientError> {
        self.state
            .protocols
            .lock
            .unlock_and_destroy()
            .map_err(ClientError::Lock)?;
        self.apply_actions()?;
        self.apply_actions()?;
        self.flush()?;
        Ok(())
    }

    pub fn create_idle_inhibitor(
        &mut self,
        surface: Option<SurfaceId>,
        reason: Option<String>,
    ) -> IdleInhibitorId {
        let id = self.state.protocols.idle_inhibit.create(surface, reason);
        let _ = self.apply_actions();
        let _ = self.flush();
        id
    }

    pub fn destroy_idle_inhibitor(&mut self, id: IdleInhibitorId) -> bool {
        let existed = self.state.protocols.idle_inhibit.destroy(id);
        let _ = self.apply_actions();
        let _ = self.flush();
        existed
    }

    pub fn create_idle_monitor(
        &mut self,
        seat: Option<String>,
        timeout_ms: u64,
    ) -> IdleNotificationId {
        let id = self
            .state
            .protocols
            .idle_monitor
            .create_notification(seat, timeout_ms);
        let _ = self.apply_actions();
        let _ = self.flush();
        id
    }

    pub fn destroy_idle_monitor(&mut self, id: IdleNotificationId) -> bool {
        let existed = self.state.protocols.idle_monitor.destroy_notification(id);
        let _ = self.apply_actions();
        let _ = self.flush();
        existed
    }

    pub fn inhibit_shortcuts(
        &mut self,
        seat: Option<String>,
        surface: SurfaceId,
    ) -> Result<ShortcutInhibitorId, ClientError> {
        let id = self
            .state
            .protocols
            .shortcut_inhibit
            .inhibit(seat, surface)
            .map_err(|err| ClientError::Protocol(err.to_string()))?;
        self.apply_actions()?;
        self.flush()?;
        Ok(id)
    }

    pub fn destroy_shortcut_inhibitor(&mut self, id: ShortcutInhibitorId) -> bool {
        let existed = self.state.protocols.shortcut_inhibit.destroy(id);
        let _ = self.apply_actions();
        let _ = self.flush();
        existed
    }

    pub fn create_background_effect(&mut self, surface: SurfaceId) -> BackgroundEffectId {
        let id = self
            .state
            .protocols
            .background_effect
            .create_effect(surface);
        let _ = self.apply_actions();
        let _ = self.flush();
        id
    }

    pub fn set_background_blur_region(
        &mut self,
        id: BackgroundEffectId,
        region: Option<InputRegion>,
    ) -> Result<(), ClientError> {
        self.state
            .protocols
            .background_effect
            .set_blur_region(id, region)
            .map_err(|err| ClientError::Protocol(err.to_string()))?;
        self.apply_actions()?;
        self.flush()?;
        Ok(())
    }

    pub fn destroy_background_effect(&mut self, id: BackgroundEffectId) -> bool {
        let existed = self.state.protocols.background_effect.destroy(id);
        let _ = self.apply_actions();
        let _ = self.flush();
        existed
    }

    pub fn capture_output(
        &mut self,
        protocol: CaptureProtocol,
        output: impl Into<String>,
        overlay_cursor: bool,
        with_damage: bool,
    ) -> CaptureId {
        let id = self.state.protocols.capture.capture_output(
            protocol,
            output,
            overlay_cursor,
            with_damage,
        );
        let _ = self.apply_actions();
        let _ = self.flush();
        id
    }

    pub fn capture_region(
        &mut self,
        protocol: CaptureProtocol,
        output: impl Into<String>,
        x: i32,
        y: i32,
        width: u32,
        height: u32,
        overlay_cursor: bool,
        with_damage: bool,
    ) -> CaptureId {
        let id = self.state.protocols.capture.capture_region(
            protocol,
            output,
            x,
            y,
            width,
            height,
            overlay_cursor,
            with_damage,
        );
        let _ = self.apply_actions();
        let _ = self.flush();
        id
    }

    pub fn capture_toplevel(
        &mut self,
        protocol: CaptureProtocol,
        toplevel: impl Into<String>,
        with_damage: bool,
    ) -> CaptureId {
        let id = self
            .state
            .protocols
            .capture
            .capture_toplevel(protocol, toplevel, with_damage);
        let _ = self.apply_actions();
        let _ = self.flush();
        id
    }

    /// Resolve a foreign toplevel by app_id, identifier, title, or exact
    /// protocol id string (for example `"12"`). Returns the live handle.
    fn resolve_foreign_toplevel(
        &self,
        name: &str,
    ) -> Option<ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1> {
        let by_proto = name.parse::<u32>().ok();
        for (oid, handle) in &self.state.foreign_toplevel_handles {
            if Some(oid.protocol_id()) == by_proto {
                return Some(handle.clone());
            }
            if let Some(info) = self.state.foreign_toplevel_info.get(oid) {
                if !info.app_id.is_empty() && info.app_id == name {
                    return Some(handle.clone());
                }
                if !info.identifier.is_empty() && info.identifier == name {
                    return Some(handle.clone());
                }
                if !info.title.is_empty() && info.title == name {
                    return Some(handle.clone());
                }
            }
        }
        None
    }

    /// Snapshot of known foreign toplevels (app_id/title/identifier).
    pub fn foreign_toplevels(&self) -> Vec<(u32, ForeignToplevelInfo)> {
        self.state
            .foreign_toplevel_info
            .iter()
            .map(|(oid, info)| (oid.protocol_id(), info.clone()))
            .collect()
    }

    /// Request capture from a foreign-toplevel image source by protocol id
    /// (from [`Self::foreign_toplevels`]). Uses ext-image-copy-capture.
    pub fn capture_toplevel_source(&mut self, handle: u32, with_damage: bool) -> CaptureId {
        let id = self
            .state
            .protocols
            .capture
            .capture_source(handle, with_damage);
        let _ = self.apply_actions();
        let _ = self.flush();
        id
    }

    /// Stage QML-rendered content for a lock surface and recommit it.
    /// The live client rasterizes color+rects into the shm buffer (see
    /// [`LockSurfaceContent`]); without staged content the surface keeps
    /// its last buffer (opaque black on first configure).
    pub fn set_lock_surface_content(
        &mut self,
        surface: LockSurfaceId,
        content: LockSurfaceContent,
    ) -> Result<(), ClientError> {
        self.state
            .protocols
            .lock
            .set_content(surface, content)
            .map_err(ClientError::Lock)?;
        // Recommit with fresh pixels when the surface is already configured.
        if self
            .state
            .protocols
            .lock
            .surface(surface)
            .map(|s| s.configured)
            .unwrap_or(false)
        {
            let _ = self.apply_lock_content(surface);
        }
        let _ = self.flush();
        Ok(())
    }

    /// Rasterize staged lock content into the live shm buffer and commit.
    fn apply_lock_content(&mut self, surface: LockSurfaceId) -> Result<(), ClientError> {
        let size = self
            .state
            .protocols
            .lock
            .surface(surface)
            .map(|state| state.logical_size)
            .unwrap_or((0, 0));
        let content = self
            .state
            .protocols
            .lock
            .surface(surface)
            .map(|state| state.content.clone())
            .unwrap_or_default();
        let Some(shm) = self.state.shm.clone() else {
            return Ok(());
        };
        if let Some(live) = self.state.lock_surfaces.get_mut(&surface) {
            let width = size.0.max(1);
            let height = size.1.max(1);
            let needs_new = live
                .buffer
                .as_ref()
                .is_none_or(|buffer| (buffer.width, buffer.height) != (width, height));
            if needs_new {
                if let Some(old) = live.buffer.take() {
                    old.destroy();
                }
                live.buffer = Some(create_shm_buffer(&shm, &self.qh, width, height)?);
            }
            if let Some(buffer) = live.buffer.as_mut() {
                rasterize_lock_content(buffer, &content);
                live.wl_surface.attach(Some(&buffer.buffer), 0, 0);
                if live.wl_surface.version() >= 4 {
                    live.wl_surface
                        .damage_buffer(0, 0, buffer.width as i32, buffer.height as i32);
                } else {
                    live.wl_surface
                        .damage(0, 0, buffer.width as i32, buffer.height as i32);
                }
            }
            live.wl_surface.commit();
        }
        Ok(())
    }

    /// Model global-shortcut ids awaiting a live transport (no Hyprland
    /// manager bound): the host should route these via the portal fallback.
    pub fn global_shortcut_fallback_ids(&self) -> &[crate::protocols::GlobalShortcutId] {
        &self.state.global_shortcut_fallback_ids
    }

    /// Whether the Hyprland global-shortcuts transport is live.
    pub fn global_shortcuts_live(&self) -> bool {
        self.state.hyprland_shortcuts_manager.is_some()
    }

    /// Input-method keys queued from a keyboard grab
    /// (`zwp_input_method_keyboard_grab_v2.key`), drained by the host.
    pub fn take_input_grab_keys(&mut self) -> Vec<crate::raw::ZwpInputMethodKeyboardGrabV2Event> {
        std::mem::take(&mut self.state.pending_grab_keys)
    }

    /// Text-input rectangle reported for the IME popup, if any.
    pub fn input_popup_rectangle(&self) -> Option<(i32, i32, i32, i32)> {
        self.state.input_method_popup_rect
    }

    /// Bind (or clear) the `wl_surface` wrapped as the IME popup. The host
    /// passes its live surface for candidate-window rendering; the next
    /// `GetInputPopupSurface` request uses it.
    pub fn set_input_popup_surface(&mut self, surface: Option<SurfaceId>) {
        self.state.input_popup_surface = surface;
        self.state
            .model
            .input_method_mut()
            .set_popup_surface(surface);
    }

    pub fn attach_capture_buffer(
        &mut self,
        id: CaptureId,
        width: u32,
        height: u32,
        stride: u32,
        format: u32,
    ) -> Result<(), ClientError> {
        self.state
            .protocols
            .capture
            .attach_buffer(id, width, height, stride, format)
            .map_err(|err| ClientError::Protocol(err.to_string()))?;
        self.apply_actions()?;
        self.flush()?;
        Ok(())
    }

    pub fn destroy_capture(&mut self, id: CaptureId) -> Result<(), ClientError> {
        self.state
            .protocols
            .capture
            .destroy_request(id)
            .map_err(|err| ClientError::Protocol(err.to_string()))?;
        self.apply_actions()?;
        self.flush()?;
        Ok(())
    }

    pub fn input_method_set_preedit_string(
        &mut self,
        text: impl Into<String>,
        cursor_begin: u32,
        cursor_end: u32,
    ) -> bool {
        let changed =
            self.state
                .model
                .input_method_mut()
                .set_preedit_string(text, cursor_begin, cursor_end);
        self.state.model.drain_input_method_requests();
        let _ = self.apply_actions();
        changed
    }

    pub fn input_method_commit_string(&mut self, text: impl Into<String>) -> bool {
        let changed = self.state.model.input_method_mut().commit_string(text);
        self.state.model.drain_input_method_requests();
        let _ = self.apply_actions();
        changed
    }

    pub fn input_method_delete_surrounding(&mut self, before: u32, after: u32) -> bool {
        let changed = self
            .state
            .model
            .input_method_mut()
            .delete_surrounding_text(before, after);
        self.state.model.drain_input_method_requests();
        let _ = self.apply_actions();
        changed
    }

    pub fn bind_global_shortcut(
        &mut self,
        name: impl Into<String>,
        description: impl Into<String>,
        trigger: impl Into<String>,
        surface: Option<SurfaceId>,
    ) -> Result<crate::protocols::GlobalShortcutId, ClientError> {
        let id = self
            .state
            .protocols
            .global_shortcuts
            .bind(name, description, trigger, surface)
            .map_err(|err| ClientError::Protocol(err.to_string()))?;
        self.state.protocols.take_actions();
        Ok(id)
    }

    pub fn unbind_global_shortcut(
        &mut self,
        id: crate::protocols::GlobalShortcutId,
    ) -> Result<(), ClientError> {
        self.state
            .protocols
            .global_shortcuts
            .unbind(id)
            .map_err(|err| ClientError::Protocol(err.to_string()))?;
        self.state.protocols.take_actions();
        Ok(())
    }

    pub fn global_shortcut_pressed(
        &mut self,
        id: crate::protocols::GlobalShortcutId,
        timestamp_ms: u64,
    ) -> Result<(), ClientError> {
        self.state
            .protocols
            .global_shortcuts
            .pressed(id, timestamp_ms)
            .map_err(|err| ClientError::Protocol(err.to_string()))
    }

    pub fn global_shortcut_released(
        &mut self,
        id: crate::protocols::GlobalShortcutId,
        timestamp_ms: u64,
    ) -> Result<(), ClientError> {
        self.state
            .protocols
            .global_shortcuts
            .released(id, timestamp_ms)
            .map_err(|err| ClientError::Protocol(err.to_string()))
    }

    pub fn take_global_shortcut_signals(&mut self) -> Vec<crate::protocols::GlobalShortcutSignal> {
        self.state.protocols.global_shortcuts.take_signals()
    }

    pub fn activate_workspace(&mut self, id: u64, activate: bool) {
        if let Some(proxy) = self.state.workspace_proxies.get(&id).cloned() {
            if activate {
                proxy.activate();
            } else {
                proxy.deactivate();
            }
            if let Some(manager) = self.state.workspace_manager.clone() {
                manager.commit();
            }
            let _ = self.flush();
        }
    }

    pub fn remove_workspace(&mut self, id: u64) {
        if let Some(proxy) = self.state.workspace_proxies.get(&id).cloned() {
            proxy.remove();
            if let Some(manager) = self.state.workspace_manager.clone() {
                manager.commit();
            }
            let _ = self.flush();
        }
    }

    pub fn create_workspace(&mut self, group_id: u64, name: impl Into<String>) {
        if let Some(group) = self.state.group_proxies.get(&group_id).cloned() {
            group.create_workspace(name.into());
            if let Some(manager) = self.state.workspace_manager.clone() {
                manager.commit();
            }
            let _ = self.flush();
        }
    }

    /// Raw-window-handle surface handle for a live surface.
    pub fn surface_handle(&self, id: SurfaceId) -> Option<SurfaceHandle> {
        self.state.live.get(&id).map(|live| live.handle.clone())
    }

    /// Drain frame callbacks delivered since the last call.
    pub fn take_frame_ready(&mut self) -> Vec<FrameInfo> {
        std::mem::take(&mut self.state.pending_redraws)
    }

    /// Create a layer-shell or xdg-toplevel surface from a spec.
    pub fn create_surface(&mut self, spec: WindowSpec) -> Result<SurfaceId, ClientError> {
        match spec.kind() {
            SurfaceKind::Layer => {
                if self.state.layer_shell.is_none() {
                    return Err(ClientError::MissingGlobal("zwlr_layer_shell_v1"));
                }
            }
            SurfaceKind::Utility => {
                if self.state.xdg_wm_base.is_none() {
                    return Err(ClientError::MissingGlobal("xdg_wm_base"));
                }
            }
            SurfaceKind::Popup => {}
        }
        let id = self.state.model.create_surface(spec)?;
        self.apply_actions()?;
        Ok(id)
    }

    /// Reload a surface with updated properties.
    pub fn reload_surface(&mut self, id: SurfaceId, spec: WindowSpec) -> Result<(), ClientError> {
        self.state.model.reload_surface(id, spec)?;
        self.apply_actions()
    }

    /// Destroy a surface explicitly.
    pub fn close_surface(&mut self, id: SurfaceId) -> Result<(), ClientError> {
        self.state.model.close_surface(id)?;
        self.apply_actions()
    }

    /// Update the input region (mask) of a surface.
    pub fn set_input_region(
        &mut self,
        id: SurfaceId,
        region: InputRegion,
    ) -> Result<(), ClientError> {
        self.state.model.set_input_region(id, region)?;
        self.apply_actions()
    }

    /// Create an xdg popup attached to a parent surface.
    pub fn create_popup(&mut self, spec: PopupSpec) -> Result<PopupId, ClientError> {
        if self.state.xdg_wm_base.is_none() {
            return Err(ClientError::MissingGlobal("xdg_wm_base"));
        }
        let popup = self.state.model.create_popup(spec)?;
        self.apply_actions()?;
        Ok(popup)
    }

    /// Close an xdg popup explicitly.
    pub fn close_popup(&mut self, popup: PopupId) -> Result<(), ClientError> {
        self.state.model.close_popup(popup)?;
        self.apply_actions()
    }

    /// Request a frame callback for a mapped surface.
    pub fn request_frame(&mut self, surface: SurfaceId) -> Result<bool, ClientError> {
        let requested = self.state.model.request_frame(surface)?;
        self.apply_actions()?;
        Ok(requested)
    }

    /// Permanently drop a closed/destroyed surface slot from the model.
    pub fn discard_surface(&mut self, surface: SurfaceId) -> bool {
        self.state.model.discard_surface(surface)
    }

    /// Dispatch already-queued compositor events without blocking.
    pub fn dispatch_pending(&mut self) -> Result<usize, ClientError> {
        let count = self.event_queue.dispatch_pending(&mut self.state)?;
        self.apply_actions()?;
        let _ = self.pump_clipboard_transfers()?;
        Ok(count)
    }

    /// Prepare a synchronized socket read so the caller can poll the
    /// connection fd itself (with a timeout, alongside other fds) instead
    /// of blocking indefinitely. Returns `None` when queued events must be
    /// dispatched first; call [`WaylandClient::dispatch_pending`] and retry.
    /// When the fd reports readable, call `read()` on the guard to fill the
    /// queue, then [`WaylandClient::dispatch_pending`].
    #[must_use]
    pub fn prepare_read(&self) -> Option<wayland_backend::client::ReadEventsGuard> {
        self.event_queue.prepare_read()
    }

    /// Poll the prepared Wayland fd (and an optional extra wakeup fd) until
    /// readable or `timeout` elapses. `None` blocks indefinitely. EINTR is
    /// retried. The guard is borrowed: on [`PollReadable::WaylandData`] call
    /// `guard.read()` and then dispatch; on other outcomes drop the guard to
    /// cancel the read preparation.
    pub fn poll_readable(
        guard: &wayland_backend::client::ReadEventsGuard,
        wake_fd: Option<std::os::unix::io::RawFd>,
        timeout: Option<Duration>,
    ) -> std::io::Result<PollReadable> {
        use std::os::fd::AsRawFd as _;
        let wl_fd = guard.connection_fd().as_raw_fd();
        let timeout_ms = timeout
            .map(|d| i32::try_from(d.as_millis()).unwrap_or(i32::MAX))
            .unwrap_or(-1);
        let mut fds = vec![libc::pollfd {
            fd: wl_fd,
            events: libc::POLLIN,
            revents: 0,
        }];
        if let Some(fd) = wake_fd {
            fds.push(libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            });
        }
        let rc = loop {
            let rc = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as _, timeout_ms) };
            if rc < 0 {
                let err = std::io::Error::last_os_error();
                if err.kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(err);
            }
            break rc;
        };
        if rc == 0 {
            return Ok(PollReadable::TimedOut);
        }
        if fds.len() > 1 && fds[1].revents & libc::POLLIN != 0 {
            return Ok(PollReadable::Wakeup);
        }
        if fds[0].revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR) != 0 {
            return Ok(PollReadable::WaylandData);
        }
        Ok(PollReadable::TimedOut)
    }

    /// Block until the compositor answers a sync request and dispatch all
    /// pending events.
    pub fn roundtrip(&mut self) -> Result<(), ClientError> {
        self.event_queue.roundtrip(&mut self.state)?;
        self.apply_actions()?;
        let _ = self.pump_clipboard_transfers()?;
        self.flush()?;
        Ok(())
    }

    /// Flush outgoing requests to the compositor.
    pub fn flush(&mut self) -> Result<(), ClientError> {
        self.conn.flush()?;
        Ok(())
    }

    fn apply_actions(&mut self) -> Result<(), ClientError> {
        loop {
            let actions = self.state.model.take_actions();
            let protocol_actions = self.state.protocols.take_actions();
            if actions.is_empty() && protocol_actions.is_empty() {
                break;
            }
            for action in actions {
                self.apply_action(action)?;
            }
            for action in protocol_actions {
                self.apply_protocol_action(action)?;
            }
        }
        self.state.retry_pending_grabs();
        Ok(())
    }

    fn apply_action(&mut self, action: Action) -> Result<(), ClientError> {
        match action {
            Action::CreateSurface {
                surface,
                generation,
                config,
                kind,
                recycled: _,
            } => {
                self.create_live_surface(surface, generation, config, kind)?;
            }
            Action::DestroySurface {
                surface,
                generation,
            } => {
                self.destroy_live_surface(surface, generation);
            }
            Action::ApplySpec { surface, config } => {
                self.apply_spec(surface, &config);
            }
            Action::AckConfigure { surface, serial } => {
                if let Some(live) = self.state.live.get(&surface) {
                    if let Some(layer) = &live.layer_surface {
                        layer.ack_configure(serial);
                    }
                }
            }
            Action::AckXdgConfigure { surface, serial } => {
                if let Some(live) = self.state.live.get(&surface) {
                    if let Some(xdg) = &live.xdg_surface {
                        xdg.ack_configure(serial);
                    }
                }
            }
            Action::AttachBuffer { surface, size } => {
                self.attach_shm_buffer(surface, size)?;
            }
            Action::CommitSurface { surface } => {
                if let Some(live) = self.state.live.get(&surface) {
                    live.wl_surface.commit();
                }
            }
            Action::RequestFrame { surface } => {
                let Some(wl_surface) = self
                    .state
                    .live
                    .get(&surface)
                    .map(|live| live.wl_surface.clone())
                else {
                    return Ok(());
                };
                let callback = wl_surface.frame(&self.qh, CallbackUdata { surface });
                if let Some(live) = self.state.live.get_mut(&surface) {
                    live.frame_callback = Some(callback);
                }
            }
            Action::FrameReady {
                surface,
                logical_size,
                buffer_size,
                scale,
                fractional,
            } => {
                self.state.pending_redraws.push(FrameInfo {
                    surface,
                    logical_size,
                    buffer_size,
                    scale,
                    fractional,
                });
            }
            Action::UpdateScale { surface, scale } => {
                self.apply_scale(surface, scale);
            }
            Action::SetInputRegion { surface, region } => {
                self.apply_input_region(surface, &region)?;
            }
            Action::CreatePopup {
                popup,
                parent,
                spec,
            } => {
                self.create_live_popup(popup, parent, spec)?;
            }
            Action::DestroyPopup { popup } => {
                self.destroy_live_popup(popup);
            }
            Action::AckPopupConfigure { popup, serial } => {
                if let Some(live) = self.state.popups.get(&popup) {
                    live.xdg_surface.ack_configure(serial);
                }
            }
            Action::CommitPopup { popup } => {
                self.commit_popup(popup)?;
            }
            Action::GrabPopup { popup } => {
                if let Some(live) = self.state.popups.get_mut(&popup) {
                    live.pending_grab = true;
                }
                self.state.retry_pending_grabs();
            }
            Action::TextInputRequest(request) => {
                self.apply_text_input_request(request);
            }
            Action::TextInputEdit(edit) => {
                self.state.pending_text_edits.push(edit);
            }
            Action::InputMethodRequest(request) => {
                if let Some(method) = self.state.input_method.clone() {
                    match &request {
                        InputMethodRequest::CommitString(text) => {
                            method.commit_string(text.clone());
                        }
                        InputMethodRequest::SetPreeditString {
                            text,
                            cursor_begin,
                            cursor_end,
                        } => {
                            method.set_preedit_string(
                                text.clone(),
                                *cursor_begin as i32,
                                *cursor_end as i32,
                            );
                        }
                        InputMethodRequest::DeleteSurroundingText {
                            before_length,
                            after_length,
                        } => {
                            method.delete_surrounding_text(*before_length, *after_length);
                        }
                        InputMethodRequest::Commit { serial } => {
                            method.commit(*serial);
                        }
                        InputMethodRequest::GrabKeyboard => {
                            let grab = method.grab_keyboard(&self.qh, ());
                            self.state.input_method_grab = Some(grab);
                            self.state
                                .model
                                .input_method_mut()
                                .set_keyboard_grabbed(true);
                        }
                        InputMethodRequest::GetInputPopupSurface { surface } => {
                            let target = surface
                                .or(self.state.input_popup_surface)
                                .or_else(|| self.state.model.input_method().popup_surface());
                            if let Some(surface_id) = target {
                                if let Some(live) = self
                                    .state
                                    .live
                                    .get(&surface_id)
                                    .and_then(|l| l.cloned_surface())
                                {
                                    let popup = method.get_input_popup_surface(&live, &self.qh, ());
                                    self.state.input_method_popup = Some(popup);
                                } else {
                                    // No live wl_surface yet: keep queued for the host.
                                    self.state.pending_input_method_requests.push(request);
                                }
                            } else {
                                self.state.pending_input_method_requests.push(request);
                            }
                        }
                    }
                } else {
                    self.state.pending_input_method_requests.push(request);
                }
            }
            Action::ClipboardRequest(request) => {
                self.apply_clipboard_request(request)?;
            }
            Action::ClipboardSelectionChanged { selection, .. } => {
                self.state.pending_clipboard_changes.push(selection);
            }
            Action::PointerFrame(_) | Action::TouchFrame(_) => {}
            Action::RepositionPopup {
                popup,
                token,
                positioner,
            } => {
                self.reposition_live_popup(popup, token, &positioner);
            }
            Action::PopupRepositioned { .. } => {}
        }
        Ok(())
    }

    fn reposition_live_popup(&mut self, popup: PopupId, token: u32, spec: &Positioner) {
        let Some(xdg_popup) = self
            .state
            .popups
            .get(&popup)
            .map(|live| live.xdg_popup.clone())
        else {
            return;
        };
        if xdg_popup.version() < 3 {
            return;
        }
        let Some(wm_base) = self.state.xdg_wm_base.clone() else {
            return;
        };
        let parent_size = self
            .state
            .model
            .popup(popup)
            .and_then(|p| self.state.model.surface(p.parent))
            .map(|surface| {
                if surface.logical_size == (0, 0) {
                    (
                        surface.resolved.width.max(1),
                        surface.resolved.height.max(1),
                    )
                } else {
                    surface.logical_size
                }
            })
            .unwrap_or((1, 1));
        let positioner = wm_base.create_positioner(&self.qh, ());
        configure_positioner(&positioner, spec, parent_size);
        xdg_popup.reposition(&positioner, token);
        positioner.destroy();
    }

    fn create_live_surface(
        &mut self,
        surface: SurfaceId,
        generation: u32,
        config: ResolvedSpec,
        kind: SurfaceKind,
    ) -> Result<(), ClientError> {
        let compositor = self
            .state
            .compositor
            .clone()
            .ok_or(ClientError::MissingGlobal("wl_compositor"))?;
        let wl_surface = compositor.create_surface(&self.qh, SurfaceRef::Surface(surface));
        let display = self.conn.display();
        let handle = SurfaceHandle::new(wl_surface.clone(), display);

        let fractional_scale = self.state.fractional_manager.as_ref().map(|manager| {
            manager.get_fractional_scale(&wl_surface, &self.qh, SurfaceRef::Surface(surface))
        });
        let viewport = self.state.viewporter.as_ref().map(|viewporter| {
            viewporter.get_viewport(&wl_surface, &self.qh, SurfaceRef::Surface(surface))
        });

        let mut layer_surface = None;
        let mut xdg_surface = None;
        let mut xdg_toplevel = None;

        match kind {
            SurfaceKind::Layer => {
                let shell = self
                    .state
                    .layer_shell
                    .clone()
                    .ok_or(ClientError::MissingGlobal("zwlr_layer_shell_v1"))?;
                let output = config
                    .output
                    .as_deref()
                    .and_then(|name| self.state.model.output_by_name(name))
                    .and_then(|id| self.state.output_proxies.get(&id).cloned());
                let layer = match config.layer {
                    Layer::Background => zwlr_layer_shell_v1::Layer::Background,
                    Layer::Bottom => zwlr_layer_shell_v1::Layer::Bottom,
                    Layer::Top => zwlr_layer_shell_v1::Layer::Top,
                    Layer::Overlay => zwlr_layer_shell_v1::Layer::Overlay,
                };
                let ls = shell.get_layer_surface(
                    &wl_surface,
                    output.as_ref(),
                    layer,
                    config.namespace.clone(),
                    &self.qh,
                    LayerSurfaceUdata { surface },
                );
                ls.set_size(config.width, config.height);
                ls.set_anchor(anchor_bits(config.anchors));
                ls.set_exclusive_zone(config.exclusive_zone);
                ls.set_margin(
                    config.margins.top,
                    config.margins.right,
                    config.margins.bottom,
                    config.margins.left,
                );
                let mode = keyboard_mode(
                    config.keyboard_interactivity,
                    self.state.layer_shell_version,
                );
                if let Some(mode) = mode {
                    ls.set_keyboard_interactivity(mode);
                }
                layer_surface = Some(ls);
            }
            SurfaceKind::Utility => {
                let wm_base = self
                    .state
                    .xdg_wm_base
                    .clone()
                    .ok_or(ClientError::MissingGlobal("xdg_wm_base"))?;
                let xdg =
                    wm_base.get_xdg_surface(&wl_surface, &self.qh, XdgSurfaceRef::Surface(surface));
                let toplevel = xdg.get_toplevel(&self.qh, ToplevelUdata(surface));
                toplevel.set_title(config.namespace.clone());
                toplevel.set_app_id("kani".to_string());
                xdg_surface = Some(xdg);
                xdg_toplevel = Some(toplevel);
            }
            SurfaceKind::Popup => {
                return Err(ClientError::Model(StateError::PopupRequiresParent));
            }
        }

        let scale = self
            .state
            .model
            .surface(surface)
            .map(|s| s.scale)
            .unwrap_or_else(|| ScaleState::new(config.scale));
        self.state
            .wl_targets
            .insert(wl_surface.id(), FocusTarget::Surface(surface));
        self.state.live.insert(
            surface,
            LiveSurface {
                generation,
                wl_surface,
                handle,
                layer_surface,
                xdg_surface,
                xdg_toplevel,
                fractional_scale,
                viewport,
                buffer: None,
                frame_callback: None,
                scale,
            },
        );
        Ok(())
    }

    fn destroy_live_surface(&mut self, surface: SurfaceId, generation: u32) {
        let Some(live) = self.state.live.remove(&surface) else {
            return;
        };
        if live.generation != generation {
            self.state.live.insert(surface, live);
            return;
        }
        // Destroy protocol objects attached to the surface through the model
        // so their cleanup actions run in the next action pass.
        self.state.protocols.idle_inhibit.surface_destroyed(surface);
        self.state
            .protocols
            .shortcut_inhibit
            .surface_destroyed(surface);
        self.state
            .protocols
            .background_effect
            .surface_destroyed(surface);
        if self.state.model.text_input().active_surface() == Some(surface) {
            self.state.model.disable_text_input();
        }
        self.state.wl_targets.remove(&live.wl_surface.id());
        if let Some(layer) = live.layer_surface {
            layer.destroy();
        }
        if let Some(toplevel) = live.xdg_toplevel {
            toplevel.destroy();
        }
        if let Some(xdg) = live.xdg_surface {
            xdg.destroy();
        }
        if let Some(scale) = live.fractional_scale {
            scale.destroy();
        }
        if let Some(viewport) = live.viewport {
            viewport.destroy();
        }
        if let Some(buffer) = live.buffer {
            buffer.destroy();
        }
        live.wl_surface.destroy();
    }

    fn apply_spec(&mut self, surface: SurfaceId, config: &ResolvedSpec) {
        let layer_version = self.state.layer_shell_version;
        let Some(live) = self.state.live.get_mut(&surface) else {
            return;
        };
        if let Some(layer) = &live.layer_surface {
            if layer_version >= 2 {
                layer.set_layer(match config.layer {
                    Layer::Background => zwlr_layer_shell_v1::Layer::Background,
                    Layer::Bottom => zwlr_layer_shell_v1::Layer::Bottom,
                    Layer::Top => zwlr_layer_shell_v1::Layer::Top,
                    Layer::Overlay => zwlr_layer_shell_v1::Layer::Overlay,
                });
            }
            layer.set_size(config.width, config.height);
            layer.set_anchor(anchor_bits(config.anchors));
            layer.set_exclusive_zone(config.exclusive_zone);
            layer.set_margin(
                config.margins.top,
                config.margins.right,
                config.margins.bottom,
                config.margins.left,
            );
            if let Some(mode) = keyboard_mode(config.keyboard_interactivity, layer_version) {
                layer.set_keyboard_interactivity(mode);
            }
        }
        if let Some(toplevel) = &live.xdg_toplevel {
            toplevel.set_title(config.namespace.clone());
        }
    }

    fn apply_scale(&mut self, surface: SurfaceId, scale: ScaleState) {
        let Some(live) = self.state.live.get_mut(&surface) else {
            return;
        };
        live.scale = scale;
        live.wl_surface.set_buffer_scale(scale.buffer_scale());
        if let Some(viewport) = &live.viewport {
            match scale.viewport_destination() {
                Some((width, height)) => viewport.set_destination(width, height),
                None => viewport.set_destination(-1, -1),
            }
        }
    }

    fn apply_input_region(
        &mut self,
        surface: SurfaceId,
        region: &InputRegion,
    ) -> Result<(), ClientError> {
        let Some(wl_surface) = self
            .state
            .live
            .get(&surface)
            .map(|live| live.wl_surface.clone())
        else {
            return Ok(());
        };
        match region {
            InputRegion::Full => wl_surface.set_input_region(None),
            InputRegion::Empty | InputRegion::Rects(_) => {
                let compositor = self
                    .state
                    .compositor
                    .clone()
                    .ok_or(ClientError::MissingGlobal("wl_compositor"))?;
                let wl_region = compositor.create_region(&self.qh, ());
                if let InputRegion::Rects(rects) = region {
                    for Rect {
                        x,
                        y,
                        width,
                        height,
                    } in rects
                    {
                        wl_region.add(*x, *y, *width, *height);
                    }
                }
                wl_surface.set_input_region(Some(&wl_region));
                wl_region.destroy();
            }
        }
        Ok(())
    }

    fn attach_shm_buffer(
        &mut self,
        surface: SurfaceId,
        size: (u32, u32),
    ) -> Result<(), ClientError> {
        if size.0 == 0 || size.1 == 0 {
            return Ok(());
        }
        let Some(live) = self.state.live.get(&surface) else {
            return Ok(());
        };
        let needs_new = live
            .buffer
            .as_ref()
            .is_none_or(|buffer| (buffer.width, buffer.height) != size);
        if needs_new {
            if let Some(live) = self.state.live.get_mut(&surface) {
                if let Some(old) = live.buffer.take() {
                    old.destroy();
                }
            }
            let shm = self
                .state
                .shm
                .clone()
                .ok_or(ClientError::MissingGlobal("wl_shm"))?;
            let buffer = create_shm_buffer(&shm, &self.qh, size.0, size.1)?;
            if let Some(live) = self.state.live.get_mut(&surface) {
                live.buffer = Some(buffer);
            }
        }
        let Some(live) = self.state.live.get_mut(&surface) else {
            return Ok(());
        };
        let Some(buffer) = live.buffer.as_ref() else {
            return Ok(());
        };
        live.wl_surface.attach(Some(&buffer.buffer), 0, 0);
        if live.wl_surface.version() >= 4 {
            live.wl_surface
                .damage_buffer(0, 0, buffer.width as i32, buffer.height as i32);
        } else {
            live.wl_surface
                .damage(0, 0, buffer.width as i32, buffer.height as i32);
        }
        Ok(())
    }

    fn create_live_popup(
        &mut self,
        popup: PopupId,
        parent: SurfaceId,
        spec: PopupSpec,
    ) -> Result<(), ClientError> {
        let compositor = self
            .state
            .compositor
            .clone()
            .ok_or(ClientError::MissingGlobal("wl_compositor"))?;
        let wm_base = self
            .state
            .xdg_wm_base
            .clone()
            .ok_or(ClientError::MissingGlobal("xdg_wm_base"))?;
        let Some(parent_live) = self.state.live.get(&parent) else {
            return Ok(());
        };
        let parent_layer = parent_live.layer_surface.clone();
        let parent_xdg = parent_live.xdg_surface.clone();

        let wl_surface = compositor.create_surface(&self.qh, SurfaceRef::Popup(popup));
        let xdg_surface =
            wm_base.get_xdg_surface(&wl_surface, &self.qh, XdgSurfaceRef::Popup(popup));

        let (parent_width, parent_height) = self
            .state
            .model
            .surface(parent)
            .map(|s| {
                let size = if s.logical_size == (0, 0) {
                    (s.resolved.width.max(1), s.resolved.height.max(1))
                } else {
                    s.logical_size
                };
                (size.0.max(1) as i32, size.1.max(1) as i32)
            })
            .unwrap_or((1, 1));

        let positioner = wm_base.create_positioner(&self.qh, ());
        let mut popup_positioner = spec.positioner();
        // Preserve the legacy plain-position popup contract for callers that
        // only set `PopupSpec.position`.
        if popup_positioner.anchor_rect == (0, 0, 0, 0)
            && popup_positioner.anchor == Anchor::None
            && popup_positioner.gravity == Gravity::None
        {
            popup_positioner = Positioner::new(spec.width, spec.height)
                .with_anchor_rect(0, 0, parent_width as u32, parent_height as u32)
                .with_anchor(Anchor::BottomLeft)
                .with_gravity(Gravity::BottomRight)
                .with_offset(spec.position.0, spec.position.1);
        }
        configure_positioner(
            &positioner,
            &popup_positioner,
            (parent_width.max(1) as u32, parent_height.max(1) as u32),
        );

        let xdg_parent = if parent_layer.is_some() {
            None
        } else {
            parent_xdg.as_ref()
        };
        let xdg_popup = xdg_surface.get_popup(xdg_parent, &positioner, &self.qh, PopupUdata(popup));
        if let Some(layer) = &parent_layer {
            layer.get_popup(&xdg_popup);
        }
        positioner.destroy();

        self.state
            .wl_targets
            .insert(wl_surface.id(), FocusTarget::Popup(popup));
        self.state.popups.insert(
            popup,
            LivePopup {
                wl_surface: wl_surface.clone(),
                xdg_surface,
                xdg_popup,
                buffer: None,
                xdg_serial: None,
                pending_configure: None,
                geometry: None,
                width: spec.width,
                height: spec.height,
                grabbed: false,
                pending_grab: false,
            },
        );
        // Initial buffer-less commit maps the popup role and waits for the
        // configure sequence.
        wl_surface.commit();
        Ok(())
    }

    fn destroy_live_popup(&mut self, popup: PopupId) {
        let Some(live) = self.state.popups.remove(&popup) else {
            return;
        };
        self.state.wl_targets.remove(&live.wl_surface.id());
        live.xdg_popup.destroy();
        live.xdg_surface.destroy();
        if let Some(buffer) = live.buffer {
            buffer.destroy();
        }
        live.wl_surface.destroy();
    }

    fn commit_popup(&mut self, popup: PopupId) -> Result<(), ClientError> {
        let Some(live) = self.state.popups.get(&popup) else {
            return Ok(());
        };
        let size = live
            .geometry
            .map(|(_, _, width, height)| (width, height))
            .filter(|(width, height)| *width > 0 && *height > 0)
            .unwrap_or((live.width, live.height));
        let wl_surface = live.wl_surface.clone();
        if size.0 > 0 && size.1 > 0 {
            let needs_new = self
                .state
                .popups
                .get(&popup)
                .and_then(|live| live.buffer.as_ref())
                .is_none_or(|buffer| (buffer.width, buffer.height) != size);
            if needs_new {
                if let Some(live) = self.state.popups.get_mut(&popup) {
                    if let Some(old) = live.buffer.take() {
                        old.destroy();
                    }
                }
                let shm = self
                    .state
                    .shm
                    .clone()
                    .ok_or(ClientError::MissingGlobal("wl_shm"))?;
                let buffer = create_shm_buffer(&shm, &self.qh, size.0, size.1)?;
                if let Some(live) = self.state.popups.get_mut(&popup) {
                    live.buffer = Some(buffer);
                }
            }
            if let Some(live) = self.state.popups.get_mut(&popup) {
                if let Some(buffer) = live.buffer.as_ref() {
                    live.wl_surface.attach(Some(&buffer.buffer), 0, 0);
                    if live.wl_surface.version() >= 4 {
                        live.wl_surface.damage_buffer(
                            0,
                            0,
                            buffer.width as i32,
                            buffer.height as i32,
                        );
                    } else {
                        live.wl_surface
                            .damage(0, 0, buffer.width as i32, buffer.height as i32);
                    }
                }
            }
        }
        wl_surface.commit();
        Ok(())
    }
}

fn wire_anchor(anchor: Anchor) -> xdg_positioner::Anchor {
    match anchor {
        Anchor::None => xdg_positioner::Anchor::None,
        Anchor::Top => xdg_positioner::Anchor::Top,
        Anchor::Bottom => xdg_positioner::Anchor::Bottom,
        Anchor::Left => xdg_positioner::Anchor::Left,
        Anchor::Right => xdg_positioner::Anchor::Right,
        Anchor::TopLeft => xdg_positioner::Anchor::TopLeft,
        Anchor::BottomLeft => xdg_positioner::Anchor::BottomLeft,
        Anchor::TopRight => xdg_positioner::Anchor::TopRight,
        Anchor::BottomRight => xdg_positioner::Anchor::BottomRight,
    }
}

fn wire_gravity(gravity: Gravity) -> xdg_positioner::Gravity {
    match gravity {
        Gravity::None => xdg_positioner::Gravity::None,
        Gravity::Top => xdg_positioner::Gravity::Top,
        Gravity::Bottom => xdg_positioner::Gravity::Bottom,
        Gravity::Left => xdg_positioner::Gravity::Left,
        Gravity::Right => xdg_positioner::Gravity::Right,
        Gravity::TopLeft => xdg_positioner::Gravity::TopLeft,
        Gravity::BottomLeft => xdg_positioner::Gravity::BottomLeft,
        Gravity::TopRight => xdg_positioner::Gravity::TopRight,
        Gravity::BottomRight => xdg_positioner::Gravity::BottomRight,
    }
}

fn wire_adjustment(adjustment: ConstraintAdjustment) -> xdg_positioner::ConstraintAdjustment {
    let mut flags = xdg_positioner::ConstraintAdjustment::empty();
    if adjustment.contains(ConstraintAdjustment::SLIDE_X) {
        flags |= xdg_positioner::ConstraintAdjustment::SlideX;
    }
    if adjustment.contains(ConstraintAdjustment::SLIDE_Y) {
        flags |= xdg_positioner::ConstraintAdjustment::SlideY;
    }
    if adjustment.contains(ConstraintAdjustment::FLIP_X) {
        flags |= xdg_positioner::ConstraintAdjustment::FlipX;
    }
    if adjustment.contains(ConstraintAdjustment::FLIP_Y) {
        flags |= xdg_positioner::ConstraintAdjustment::FlipY;
    }
    if adjustment.contains(ConstraintAdjustment::RESIZE_X) {
        flags |= xdg_positioner::ConstraintAdjustment::ResizeX;
    }
    if adjustment.contains(ConstraintAdjustment::RESIZE_Y) {
        flags |= xdg_positioner::ConstraintAdjustment::ResizeY;
    }
    flags
}

fn configure_positioner(
    positioner: &xdg_positioner::XdgPositioner,
    spec: &Positioner,
    parent_size: (u32, u32),
) {
    positioner.set_size(spec.size.0.max(1) as i32, spec.size.1.max(1) as i32);
    let (ax, ay, aw, ah) = spec.anchor_rect;
    let (parent_w, parent_h) = spec
        .parent_size
        .unwrap_or((parent_size.0.max(1), parent_size.1.max(1)));
    // An empty anchor rect behaves like the legacy full-parent anchor rect.
    let (ax, ay, aw, ah) = if aw == 0 && ah == 0 {
        (ax, ay, parent_w, parent_h)
    } else {
        (ax, ay, aw, ah)
    };
    positioner.set_anchor_rect(ax, ay, aw.max(1) as i32, ah.max(1) as i32);
    positioner.set_anchor(wire_anchor(spec.anchor));
    positioner.set_gravity(wire_gravity(spec.gravity));
    positioner.set_constraint_adjustment(wire_adjustment(spec.constraint_adjustment));
    positioner.set_offset(spec.offset.0, spec.offset.1);
    if positioner.version() >= 3 {
        if spec.reactive {
            positioner.set_reactive();
        }
        positioner.set_parent_size(parent_w as i32, parent_h as i32);
        if let Some(serial) = spec.parent_configure {
            positioner.set_parent_configure(serial);
        }
    }
}

fn anchor_bits(anchors: Anchors) -> zwlr_layer_surface_v1::Anchor {
    zwlr_layer_surface_v1::Anchor::from_bits_truncate(anchors.bits_u32())
}

fn map_pointer_axis(axis: WEnum<wl_pointer::Axis>) -> Option<PointerAxis> {
    match axis {
        WEnum::Value(wl_pointer::Axis::VerticalScroll) => Some(PointerAxis::VerticalScroll),
        WEnum::Value(wl_pointer::Axis::HorizontalScroll) => Some(PointerAxis::HorizontalScroll),
        _ => None,
    }
}

fn pointer_axis_index(axis: WEnum<wl_pointer::Axis>) -> Option<usize> {
    match axis {
        WEnum::Value(wl_pointer::Axis::VerticalScroll) => Some(0),
        WEnum::Value(wl_pointer::Axis::HorizontalScroll) => Some(1),
        _ => None,
    }
}

impl Dispatch<wl_touch::WlTouch, ()> for ClientState {
    fn event(
        state: &mut Self,
        _touch: &wl_touch::WlTouch,
        event: wl_touch::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        match event {
            wl_touch::Event::Down {
                serial,
                time,
                surface,
                id,
                x,
                y,
            } => {
                state.last_input_serial = serial;
                state.last_touch_time = time;
                if let Some(target) = state.resolve_target(&surface) {
                    state
                        .model
                        .handle_event(CompositorEvent::Touch(TouchEvent::Down {
                            id,
                            target,
                            x,
                            y,
                            time,
                            serial,
                        }));
                }
            }
            wl_touch::Event::Up { serial, time, id } => {
                state.last_input_serial = serial;
                state.last_touch_time = time;
                state
                    .model
                    .handle_event(CompositorEvent::Touch(TouchEvent::Up { id, time, serial }));
            }
            wl_touch::Event::Motion { time, id, x, y } => {
                state.last_touch_time = time;
                state
                    .model
                    .handle_event(CompositorEvent::Touch(TouchEvent::Motion {
                        id,
                        x,
                        y,
                        time,
                    }));
            }
            wl_touch::Event::Frame => {
                state
                    .model
                    .handle_event(CompositorEvent::Touch(TouchEvent::Frame {
                        time: state.last_touch_time,
                    }));
            }
            wl_touch::Event::Cancel => {
                state
                    .model
                    .handle_event(CompositorEvent::Touch(TouchEvent::Cancel));
            }
            _ => {}
        }
    }
}

fn keyboard_mode(
    mode: KeyboardInteractivity,
    layer_shell_version: u32,
) -> Option<zwlr_layer_surface_v1::KeyboardInteractivity> {
    match mode {
        KeyboardInteractivity::None => Some(zwlr_layer_surface_v1::KeyboardInteractivity::None),
        KeyboardInteractivity::Exclusive => {
            Some(zwlr_layer_surface_v1::KeyboardInteractivity::Exclusive)
        }
        KeyboardInteractivity::OnDemand => {
            if layer_shell_version >= 4 {
                Some(zwlr_layer_surface_v1::KeyboardInteractivity::OnDemand)
            } else {
                // Older compositors do not know enum value 2; stay safe and
                // fall back to no keyboard focus instead of a protocol error.
                Some(zwlr_layer_surface_v1::KeyboardInteractivity::None)
            }
        }
    }
}

impl WaylandClient {
    fn apply_clipboard_request(&mut self, request: ClipboardRequest) -> Result<(), ClientError> {
        match request {
            ClipboardRequest::OfferSelection {
                selection,
                mime_types,
            } => {
                let serial = self.state.last_input_serial;
                if selection == SelectionKind::Clipboard {
                    let Some(manager) = self.state.data_device_manager.clone() else {
                        return Ok(());
                    };
                    let Some(device) = self.state.data_device.clone() else {
                        return Ok(());
                    };
                    if let Some((_, old)) = self.state.data_source.take() {
                        old.destroy();
                    }
                    let source = manager.create_data_source(&self.qh, DataSourceUdata(selection));
                    for mime in &mime_types {
                        source.offer(mime.clone());
                    }
                    device.set_selection(Some(&source), serial);
                    self.state.data_source = Some((selection, source));
                } else {
                    let Some(manager) = self.state.primary_manager.clone() else {
                        return Ok(());
                    };
                    let Some(device) = self.state.primary_device.clone() else {
                        return Ok(());
                    };
                    if let Some((_, old)) = self.state.primary_source.take() {
                        old.destroy();
                    }
                    let source = manager.create_source(&self.qh, PrimarySourceUdata(selection));
                    for mime in &mime_types {
                        source.offer(mime.clone());
                    }
                    device.set_selection(Some(&source), serial);
                    self.state.primary_source = Some((selection, source));
                }
            }
            ClipboardRequest::ClearSelection(selection) => {
                let serial = self.state.last_input_serial;
                if selection == SelectionKind::Clipboard {
                    if let Some(device) = self.state.data_device.clone() {
                        device.set_selection(None, serial);
                    }
                    if let Some((_, old)) = self.state.data_source.take() {
                        old.destroy();
                    }
                } else {
                    if let Some(device) = self.state.primary_device.clone() {
                        device.set_selection(None, serial);
                    }
                    if let Some((_, old)) = self.state.primary_source.take() {
                        old.destroy();
                    }
                }
            }
            ClipboardRequest::Receive {
                offer,
                mime,
                transfer,
            } => {
                let Some(proxy) = self.state.offer_proxies.get(&offer).cloned() else {
                    return Ok(());
                };
                let (read_file, write_file) = create_pipe_nonblock()?;
                match proxy {
                    OfferProxy::Data(offer) => offer.receive(mime, write_file.as_fd()),
                    OfferProxy::Primary(offer) => offer.receive(mime, write_file.as_fd()),
                }
                drop(write_file);
                let selection = self.state.offer_kinds.get(&offer).copied();
                self.state.pending_transfers.push(PendingTransfer {
                    transfer,
                    selection,
                    file: read_file,
                    eof: false,
                });
            }
            ClipboardRequest::AcceptDnd {
                serial,
                mime,
                action,
            } => {
                let Some(offer_id) = self.state.model.clipboard().dnd().offer else {
                    return Ok(());
                };
                if let Some(OfferProxy::Data(offer)) =
                    self.state.offer_proxies.get(&offer_id).cloned()
                {
                    let _ = action;
                    offer.accept(serial, Some(mime));
                }
            }
            ClipboardRequest::FinishDnd { offer, action } => {
                if let Some(OfferProxy::Data(offer)) = self.state.offer_proxies.get(&offer).cloned()
                {
                    offer.finish();
                    let _ = action;
                }
            }
        }
        Ok(())
    }

    fn apply_text_input_request(&mut self, request: TextInputRequest) {
        let Some(text_input) = self.state.text_input.clone() else {
            return;
        };
        match request {
            TextInputRequest::Enable => text_input.enable(),
            TextInputRequest::Disable => text_input.disable(),
            TextInputRequest::SetSurroundingText(surrounding) => {
                text_input.set_surrounding_text(
                    surrounding.text,
                    surrounding.cursor as i32,
                    surrounding.anchor as i32,
                );
            }
            TextInputRequest::SetContentType(content_type) => {
                let hint = zwp_text_input_v3::ContentHint::from_bits_truncate(content_type.hint);
                let purpose = zwp_text_input_v3::ContentPurpose::try_from(content_type.purpose)
                    .unwrap_or(zwp_text_input_v3::ContentPurpose::Normal);
                text_input.set_content_type(hint, purpose);
            }
            TextInputRequest::SetCursorRectangle(rect) => {
                text_input.set_cursor_rectangle(
                    rect.x,
                    rect.y,
                    rect.width as i32,
                    rect.height as i32,
                );
            }
            TextInputRequest::SetTextChangeCause(cause) => {
                let cause = match cause.to_wire() {
                    1 => zwp_text_input_v3::ChangeCause::Other,
                    _ => zwp_text_input_v3::ChangeCause::InputMethod,
                };
                text_input.set_text_change_cause(cause);
            }
            TextInputRequest::Commit => text_input.commit(),
        }
    }

    fn apply_protocol_action(&mut self, action: SessionProtocolAction) -> Result<(), ClientError> {
        match action {
            SessionProtocolAction::Lock(action) => self.apply_lock_action(action)?,
            SessionProtocolAction::Capture(action) => self.apply_capture_action(action)?,
            SessionProtocolAction::IdleInhibit(action) => match action {
                IdleInhibitAction::CreateInhibitor { id, surface } => {
                    let Some(manager) = self.state.idle_inhibit_manager.clone() else {
                        return Ok(());
                    };
                    let wl_surface = surface
                        .and_then(|surface| {
                            self.state
                                .live
                                .get(&surface)
                                .map(|live| live.wl_surface.clone())
                        })
                        .or_else(|| {
                            self.state
                                .live
                                .values()
                                .next()
                                .map(|live| live.wl_surface.clone())
                        });
                    if let Some(wl_surface) = wl_surface {
                        let inhibitor = manager.create_inhibitor(&wl_surface, &self.qh, ());
                        self.state.idle_inhibitors.insert(id, inhibitor);
                    }
                }
                IdleInhibitAction::DestroyInhibitor { id } => {
                    if let Some(inhibitor) = self.state.idle_inhibitors.remove(&id) {
                        inhibitor.destroy();
                    }
                }
            },
            SessionProtocolAction::IdleMonitor(action) => match action {
                IdleMonitorAction::CreateNotification {
                    id,
                    seat,
                    timeout_ms,
                } => {
                    let Some(notifier) = self.state.idle_notifier.clone() else {
                        return Ok(());
                    };
                    let seat_proxy = seat
                        .as_deref()
                        .and_then(|name| {
                            self.state
                                .seats
                                .iter()
                                .find(|(_, runtime)| runtime.name.as_deref() == Some(name))
                                .and_then(|(object, _)| {
                                    self.state.seat_proxies.get(object).cloned()
                                })
                        })
                        .or_else(|| self.state.primary_seat.clone());
                    if let Some(seat_proxy) = seat_proxy {
                        let notification = notifier.get_idle_notification(
                            timeout_ms.min(u32::MAX as u64) as u32,
                            &seat_proxy,
                            &self.qh,
                            IdleNotificationUdata(id),
                        );
                        self.state.idle_notifications.insert(id, notification);
                    }
                }
                IdleMonitorAction::DestroyNotification { id } => {
                    if let Some(notification) = self.state.idle_notifications.remove(&id) {
                        notification.destroy();
                    }
                }
                IdleMonitorAction::NotifyActivity => {}
            },
            SessionProtocolAction::ShortcutInhibit(action) => match action {
                ShortcutInhibitAction::CreateInhibitor { id, seat, surface } => {
                    let Some(manager) = self.state.shortcut_inhibit_manager.clone() else {
                        return Ok(());
                    };
                    let Some(wl_surface) = self
                        .state
                        .live
                        .get(&surface)
                        .map(|live| live.wl_surface.clone())
                    else {
                        return Ok(());
                    };
                    let seat_proxy = seat
                        .as_deref()
                        .and_then(|name| {
                            self.state
                                .seats
                                .iter()
                                .find(|(_, runtime)| runtime.name.as_deref() == Some(name))
                                .and_then(|(object, _)| {
                                    self.state.seat_proxies.get(object).cloned()
                                })
                        })
                        .or_else(|| self.state.primary_seat.clone());
                    let Some(seat_proxy) = seat_proxy else {
                        return Ok(());
                    };
                    let inhibitor = manager.inhibit_shortcuts(
                        &wl_surface,
                        &seat_proxy,
                        &self.qh,
                        ShortcutInhibitorUdata(id),
                    );
                    self.state.shortcut_inhibitors.insert(id, inhibitor);
                }
                ShortcutInhibitAction::DestroyInhibitor { id } => {
                    if let Some(inhibitor) = self.state.shortcut_inhibitors.remove(&id) {
                        inhibitor.destroy();
                    }
                }
            },
            SessionProtocolAction::BackgroundEffect(action) => match action {
                BackgroundEffectAction::CreateEffect { id, surface } => {
                    let Some(manager) = self.state.background_effect_manager.clone() else {
                        return Ok(());
                    };
                    let Some(wl_surface) = self
                        .state
                        .live
                        .get(&surface)
                        .map(|live| live.wl_surface.clone())
                    else {
                        return Ok(());
                    };
                    let effect = manager.get_background_effect(&wl_surface, &self.qh, ());
                    self.state.background_effects.insert(id, effect);
                }
                BackgroundEffectAction::SetBlurRegion { id, region } => {
                    let Some(effect) = self.state.background_effects.get(&id).cloned() else {
                        return Ok(());
                    };
                    match region {
                        Some(region) => {
                            let Some(compositor) = self.state.compositor.clone() else {
                                return Ok(());
                            };
                            let wl_region = compositor.create_region(&self.qh, ());
                            if let InputRegion::Rects(rects) = &region {
                                for Rect {
                                    x,
                                    y,
                                    width,
                                    height,
                                } in rects
                                {
                                    wl_region.add(*x, *y, *width, *height);
                                }
                            } else if region == InputRegion::Full {
                                wl_region.add(0, 0, i32::MAX / 2, i32::MAX / 2);
                            }
                            effect.set_blur_region(Some(&wl_region));
                            wl_region.destroy();
                        }
                        None => effect.set_blur_region(None),
                    }
                }
                BackgroundEffectAction::DestroyEffect { id } => {
                    if let Some(effect) = self.state.background_effects.remove(&id) {
                        effect.destroy();
                    }
                }
            },
            SessionProtocolAction::GlobalShortcut(action) => {
                use crate::protocols::GlobalShortcutAction;
                match action {
                    GlobalShortcutAction::Bind {
                        id,
                        name,
                        description,
                        trigger,
                        ..
                    } => {
                        if let Some(manager) = self.state.hyprland_shortcuts_manager.clone() {
                            let proxy = manager.register_shortcut(
                                name.clone(),
                                "kani".to_string(),
                                description.clone(),
                                trigger.clone(),
                                &self.qh,
                                ShortcutUdata(id),
                            );
                            self.state.hyprland_shortcut_proxies.insert(id, proxy);
                            let _ = self.state.protocols.global_shortcuts.bound(id);
                        } else {
                            // No Hyprland manager on this compositor (e.g. older
                            // KWin): keep the model-only fallback explicitly so
                            // the host can route via the portal path instead of
                            // silently dropping the registration.
                            if !self.state.global_shortcut_fallback_ids.contains(&id) {
                                self.state.global_shortcut_fallback_ids.push(id);
                            }
                        }
                    }
                    GlobalShortcutAction::Unbind { id } => {
                        if let Some(proxy) = self.state.hyprland_shortcut_proxies.remove(&id) {
                            proxy.destroy();
                        }
                        self.state.global_shortcut_fallback_ids.retain(|f| *f != id);
                    }
                }
            }
        }
        Ok(())
    }

    fn apply_lock_action(&mut self, action: LockAction) -> Result<(), ClientError> {
        match action {
            LockAction::Lock { serial: _ } => {
                let Some(manager) = self.state.session_lock_manager.clone() else {
                    return Ok(());
                };
                if let Some(old) = self.state.session_lock.take() {
                    old.destroy();
                }
                self.state.session_lock_acked = false;
                let lock = manager.lock(&self.qh, ());
                self.state.session_lock = Some(lock);
            }
            LockAction::CreateSurface { surface, spec } => {
                let Some(lock) = self.state.session_lock.clone() else {
                    return Ok(());
                };
                let Some(compositor) = self.state.compositor.clone() else {
                    return Ok(());
                };
                let wl_surface =
                    compositor.create_surface(&self.qh, SurfaceRef::Surface(SurfaceId(0)));
                let output = spec
                    .output
                    .as_deref()
                    .and_then(|name| self.state.model.output_by_name(name))
                    .and_then(|id| self.state.output_proxies.get(&id).cloned())
                    .or_else(|| self.state.output_proxies.values().next().cloned());
                let Some(output) = output else {
                    wl_surface.destroy();
                    return Ok(());
                };
                let lock_surface = lock.get_lock_surface(
                    &wl_surface,
                    &output,
                    &self.qh,
                    LockSurfaceUdata(surface),
                );
                self.state.lock_surfaces.insert(
                    surface,
                    LiveLockSurface {
                        wl_surface,
                        lock_surface,
                        buffer: None,
                    },
                );
            }
            LockAction::AckConfigure { surface, serial } => {
                if let Some(live) = self.state.lock_surfaces.get(&surface) {
                    live.lock_surface.ack_configure(serial);
                }
            }
            LockAction::CommitSurface { surface } => {
                self.apply_lock_content(surface)?;
            }
            LockAction::DestroySurface { surface } => {
                if let Some(live) = self.state.lock_surfaces.remove(&surface) {
                    live.lock_surface.destroy();
                    if let Some(buffer) = live.buffer {
                        buffer.destroy();
                    }
                    live.wl_surface.destroy();
                }
            }
            LockAction::UnlockAndDestroy => {
                if let Some(lock) = self.state.session_lock.take() {
                    if self.state.session_lock_acked {
                        lock.unlock_and_destroy();
                    } else {
                        lock.destroy();
                    }
                }
                self.state.session_lock_acked = false;
            }
        }
        Ok(())
    }

    fn apply_capture_action(&mut self, action: CaptureAction) -> Result<(), ClientError> {
        match action {
            CaptureAction::CreateFrame { request, protocol } => {
                let Some(req) = self.state.protocols.capture.request(request).cloned() else {
                    return Ok(());
                };
                let mut live = LiveCaptureFrame::new(protocol);
                match protocol {
                    CaptureProtocol::WlrScreencopy => {
                        let Some(manager) = self.state.screencopy_manager.clone() else {
                            let _ =
                                self.state
                                    .protocols
                                    .capture
                                    .handle_event(CaptureEvent::Failed {
                                        request,
                                        reason: "zwlr_screencopy_manager_v1 not bound".into(),
                                    });
                            return Ok(());
                        };
                        let output_name = req.target.output_name().unwrap_or("");
                        let output = self
                            .state
                            .model
                            .output_by_name(output_name)
                            .and_then(|id| self.state.output_proxies.get(&id).cloned())
                            .or_else(|| self.state.output_proxies.values().next().cloned());
                        let Some(output) = output else {
                            let _ =
                                self.state
                                    .protocols
                                    .capture
                                    .handle_event(CaptureEvent::Failed {
                                        request,
                                        reason: "capture output not found".into(),
                                    });
                            return Ok(());
                        };
                        let overs = if req.overlay_cursor { 1 } else { 0 };
                        let frame = match &req.target {
                            crate::protocols::CaptureTarget::Region {
                                x,
                                y,
                                width,
                                height,
                                ..
                            } => manager.capture_output_region(
                                overs,
                                &output,
                                *x,
                                *y,
                                *width as i32,
                                *height as i32,
                                &self.qh,
                                CaptureUdata(request),
                            ),
                            _ => manager.capture_output(
                                overs,
                                &output,
                                &self.qh,
                                CaptureUdata(request),
                            ),
                        };
                        live.wlr_frame = Some(frame);
                    }
                    CaptureProtocol::ExtImageCopy => {
                        let Some(copy_manager) = self.state.image_copy_manager.clone() else {
                            let _ =
                                self.state
                                    .protocols
                                    .capture
                                    .handle_event(CaptureEvent::Failed {
                                        request,
                                        reason: "ext_image_copy_capture_manager_v1 not bound"
                                            .into(),
                                    });
                            return Ok(());
                        };
                        // Region captures on ext-image-copy have no source
                        // factory of their own: fall back to the full output
                        // source and let the caller crop (documented limit;
                        // wlr-screencopy handles true regions natively).
                        let source = match &req.target {
                            CaptureTarget::Output(name)
                            | CaptureTarget::Region { output: name, .. } => {
                                let Some(source_manager) = self.state.image_source_manager.clone()
                                else {
                                    let _ = self
                                        .state
                                        .protocols
                                        .capture
                                        .handle_event(CaptureEvent::Failed {
                                        request,
                                        reason:
                                            "ext_output_image_capture_source_manager_v1 not bound"
                                                .into(),
                                    });
                                    return Ok(());
                                };
                                let output = self
                                    .state
                                    .model
                                    .output_by_name(name)
                                    .and_then(|id| self.state.output_proxies.get(&id).cloned())
                                    .or_else(|| self.state.output_proxies.values().next().cloned());
                                let Some(output) = output else {
                                    let _ = self.state.protocols.capture.handle_event(
                                        CaptureEvent::Failed {
                                            request,
                                            reason: "capture output not found".into(),
                                        },
                                    );
                                    return Ok(());
                                };
                                source_manager.create_source(&output, &self.qh, ())
                            }
                            CaptureTarget::Toplevel(name) => {
                                let Some(handle) = self.resolve_foreign_toplevel(name) else {
                                    let _ = self.state.protocols.capture.handle_event(CaptureEvent::Failed {
                                        request,
                                        reason: format!(
                                            "foreign toplevel '{name}' not found (ext_foreign_toplevel_list_v1 required)"
                                        ),
                                    });
                                    return Ok(());
                                };
                                let Some(source_manager) =
                                    self.state.foreign_toplevel_source_manager.clone()
                                else {
                                    let _ = self.state.protocols.capture.handle_event(CaptureEvent::Failed {
                                        request,
                                        reason: "ext_foreign_toplevel_image_capture_source_manager_v1 not bound".into(),
                                    });
                                    return Ok(());
                                };
                                source_manager.create_source(&handle, &self.qh, ())
                            }
                            CaptureTarget::Source { handle } => {
                                let proto_id = *handle;
                                let Some(handle) = self
                                    .state
                                    .foreign_toplevel_handles
                                    .values()
                                    .find(|h| h.id().protocol_id() == proto_id)
                                    .cloned()
                                else {
                                    let _ = self.state.protocols.capture.handle_event(
                                        CaptureEvent::Failed {
                                            request,
                                            reason: format!(
                                                "foreign toplevel handle {proto_id} not found"
                                            ),
                                        },
                                    );
                                    return Ok(());
                                };
                                let Some(source_manager) =
                                    self.state.foreign_toplevel_source_manager.clone()
                                else {
                                    let _ = self.state.protocols.capture.handle_event(CaptureEvent::Failed {
                                        request,
                                        reason: "ext_foreign_toplevel_image_capture_source_manager_v1 not bound".into(),
                                    });
                                    return Ok(());
                                };
                                source_manager.create_source(&handle, &self.qh, ())
                            }
                        };
                        let options =
                            ext_image_copy_capture_manager_v1::Options::from_bits_truncate(
                                if req.overlay_cursor { 1 } else { 0 },
                            );
                        let session = copy_manager.create_session(
                            &source,
                            options,
                            &self.qh,
                            CaptureSessionUdata(request),
                        );
                        live.ext_source = Some(source);
                        live.ext_session = Some(session);
                    }
                }
                self.state.capture_live.insert(request, live);
            }
            CaptureAction::CopyBuffer { request, buffer } => {
                let Some(shm) = self.state.shm.clone() else {
                    return Ok(());
                };
                let shm_buffer = create_shm_buffer_strided(
                    &shm,
                    &self.qh,
                    buffer.width,
                    buffer.height,
                    buffer.stride,
                )?;
                if let Some(live) = self.state.capture_live.get_mut(&request) {
                    if let Some(frame) = live.ext_frame.clone() {
                        frame.attach_buffer(&shm_buffer.buffer);
                        frame.damage_buffer(0, 0, buffer.width as i32, buffer.height as i32);
                        frame.capture();
                        live.ext_frame_created_or_capture = true;
                    }
                    live.buffer = Some(shm_buffer);
                }
            }
            CaptureAction::FrameCompleted { request, .. }
            | CaptureAction::FrameFailed { request, .. } => {
                let _ = request;
                self.state.capture_notifications.push(action);
            }
            CaptureAction::DestroyFrame { request } => {
                if let Some(live) = self.state.capture_live.remove(&request) {
                    if let Some(frame) = live.wlr_frame {
                        frame.destroy();
                    }
                    if let Some(frame) = live.ext_frame {
                        frame.destroy();
                    }
                    if let Some(session) = live.ext_session {
                        session.destroy();
                    }
                    if let Some(source) = live.ext_source {
                        source.destroy();
                    }
                    if let Some(buffer) = live.buffer {
                        buffer.destroy();
                    }
                }
            }
        }
        Ok(())
    }
}

fn create_memfd() -> io::Result<File> {
    let name = CString::new("kani-wayland-shm").expect("static name has no NUL");
    let fd = unsafe { libc::memfd_create(name.as_ptr(), libc::MFD_CLOEXEC) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { File::from_raw_fd(fd) })
}

fn create_pipe_nonblock() -> io::Result<(File, File)> {
    let mut fds = [0i32; 2];
    let result = unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC | libc::O_NONBLOCK) };
    if result != 0 {
        return Err(io::Error::last_os_error());
    }
    let read = unsafe { File::from_raw_fd(fds[0]) };
    let write = unsafe { File::from_raw_fd(fds[1]) };
    Ok((read, write))
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

fn create_shm_buffer(
    shm: &wl_shm::WlShm,
    qh: &QueueHandle<ClientState>,
    width: u32,
    height: u32,
) -> Result<ShmBuffer, ClientError> {
    let stride = i32::try_from(width)
        .ok()
        .and_then(|width| width.checked_mul(4))
        .ok_or(ClientError::InvalidBufferSize(width, height))?;
    create_shm_buffer_strided(shm, qh, width, height, stride as u32)
}

/// Rasterize staged QML lock content into a shm buffer (ARGB8888, top-down).
/// Pixels are `[B, G, R, A]` in memory (little-endian ARGB8888). The background
/// is `content.color` (default opaque black); rects paint in order with
/// straight-alpha source-over blending. This is the CPU fallback that lets the
/// QML `WlSessionLockSurface.contentItem` scene reach the lock surface without
/// a GPU/wgpu surface (lock surfaces have no `SurfaceHandle`).
fn rasterize_lock_content(buffer: &mut ShmBuffer, content: &LockSurfaceContent) {
    use std::os::fd::AsRawFd as _;
    let width = buffer.width as i32;
    let height = buffer.height as i32;
    let stride = width.saturating_mul(4);
    let len = stride.saturating_mul(height);
    if len <= 0 {
        return;
    }
    let ptr = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            len as usize,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_SHARED,
            buffer._file.as_raw_fd(),
            0,
        )
    };
    if ptr == libc::MAP_FAILED {
        return;
    }
    let pixels = unsafe { std::slice::from_raw_parts_mut(ptr as *mut u8, len as usize) };
    let bg = content.color.unwrap_or([0, 0, 0, 255]);
    let bg_bgra = [bg[2], bg[1], bg[0], bg[3]];
    for row in pixels.chunks_exact_mut(stride.max(1) as usize) {
        for px in row.chunks_exact_mut(4) {
            px.copy_from_slice(&bg_bgra);
        }
    }
    for &(x, y, w, h, color) in &content.rects {
        let x0 = x.max(0);
        let y0 = y.max(0);
        let x1 = (x as i64 + w as i64).min(width as i64).max(0) as i32;
        let y1 = (y as i64 + h as i64).min(height as i64).max(0) as i32;
        if x1 <= x0 || y1 <= y0 {
            continue;
        }
        let (sr, sg, sb, sa) = (
            color[0] as u32,
            color[1] as u32,
            color[2] as u32,
            color[3] as u32,
        );
        let inv_a = 255 - sa;
        for yy in y0..y1 {
            let row_off = (yy * stride) as usize;
            for xx in x0..x1 {
                let off = row_off + (xx * 4) as usize;
                if off + 4 > pixels.len() {
                    continue;
                }
                let (db, dg, dr, da) = (
                    pixels[off] as u32,
                    pixels[off + 1] as u32,
                    pixels[off + 2] as u32,
                    pixels[off + 3] as u32,
                );
                let out_r = (sr * sa + dr * inv_a + 127) / 255;
                let out_g = (sg * sa + dg * inv_a + 127) / 255;
                let out_b = (sb * sa + db * inv_a + 127) / 255;
                let out_a = sa + (da * inv_a + 127) / 255;
                pixels[off] = out_b.min(255) as u8;
                pixels[off + 1] = out_g.min(255) as u8;
                pixels[off + 2] = out_r.min(255) as u8;
                pixels[off + 3] = out_a.min(255) as u8;
            }
        }
    }
    unsafe {
        libc::msync(ptr, len as usize, libc::MS_SYNC);
        libc::munmap(ptr, len as usize);
    }
}

fn create_shm_buffer_strided(
    shm: &wl_shm::WlShm,
    qh: &QueueHandle<ClientState>,
    width: u32,
    height: u32,
    stride_u32: u32,
) -> Result<ShmBuffer, ClientError> {
    if width == 0 || height == 0 {
        return Err(ClientError::InvalidBufferSize(width, height));
    }
    let width_i32 =
        i32::try_from(width).map_err(|_| ClientError::InvalidBufferSize(width, height))?;
    let height_i32 =
        i32::try_from(height).map_err(|_| ClientError::InvalidBufferSize(width, height))?;
    let stride =
        i32::try_from(stride_u32).map_err(|_| ClientError::InvalidBufferSize(width, height))?;
    if stride < width_i32.saturating_mul(4) {
        return Err(ClientError::InvalidBufferSize(width, height));
    }
    let size = stride
        .checked_mul(height_i32)
        .ok_or(ClientError::InvalidBufferSize(width, height))?;
    if size <= 0 {
        return Err(ClientError::InvalidBufferSize(width, height));
    }
    let file = create_memfd()?;
    file.set_len(size as u64)?;
    let pool = shm.create_pool(file.as_fd(), size, qh, ());
    let buffer = pool.create_buffer(
        0,
        width_i32,
        height_i32,
        stride,
        wl_shm::Format::Argb8888,
        qh,
        (),
    );
    Ok(ShmBuffer {
        buffer,
        pool,
        width,
        height,
        _file: file,
    })
}

// ---------------------------------------------------------------------------
// Dispatch implementations
// ---------------------------------------------------------------------------

macro_rules! delegate_ignore {
    ($iface:ty, $udata:ty) => {
        impl Dispatch<$iface, $udata> for ClientState {
            fn event(
                _state: &mut Self,
                _proxy: &$iface,
                _event: <$iface as Proxy>::Event,
                _data: &$udata,
                _conn: &Connection,
                _qh: &QueueHandle<Self>,
            ) {
            }
        }
    };
}

delegate_ignore!(wl_compositor::WlCompositor, ());
delegate_ignore!(wl_shm_pool::WlShmPool, ());
delegate_ignore!(wl_region::WlRegion, ());
delegate_ignore!(wl_buffer::WlBuffer, ());
delegate_ignore!(zwlr_layer_shell_v1::ZwlrLayerShellV1, ());
delegate_ignore!(xdg_positioner::XdgPositioner, ());
delegate_ignore!(wp_viewporter::WpViewporter, ());
delegate_ignore!(wp_viewport::WpViewport, SurfaceRef);
delegate_ignore!(
    wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
    ()
);

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for ClientState {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _data: &GlobalListContents,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            wl_registry::Event::Global {
                name,
                interface,
                version,
            } => {
                state.model.handle_event(CompositorEvent::GlobalAdded {
                    name,
                    interface: interface.clone(),
                    version,
                });
                match interface.as_str() {
                    "wl_output" => state.bind_output(registry, name, version, qh),
                    "wl_seat" => state.bind_seat(registry, name, version, qh),
                    _ => {}
                }
            }
            wl_registry::Event::GlobalRemove { name } => {
                state
                    .model
                    .handle_event(CompositorEvent::GlobalRemoved { name });
                // Live input-method / shortcut / foreign-toplevel globals
                // disappearing must tear down their objects cleanly.
                if state
                    .input_method_manager
                    .as_ref()
                    .is_some_and(|m| m.id().protocol_id() == name)
                {
                    state.teardown_input_method();
                    state.input_method_manager = None;
                }
                if state
                    .hyprland_shortcuts_manager
                    .as_ref()
                    .is_some_and(|m| m.id().protocol_id() == name)
                {
                    for (_, proxy) in state.hyprland_shortcut_proxies.drain() {
                        proxy.destroy();
                    }
                    state.hyprland_shortcuts_manager = None;
                }
                if state
                    .foreign_toplevel_manager
                    .as_ref()
                    .is_some_and(|m| m.id().protocol_id() == name)
                {
                    for (_, handle) in state.foreign_toplevel_handles.drain() {
                        handle.destroy();
                    }
                    state.foreign_toplevel_info.clear();
                    state.foreign_toplevel_manager = None;
                }
                if let Some(output) = state.outputs.remove(&name) {
                    state.output_proxies.remove(&output);
                    state.output_by_object.retain(|_, value| *value != output);
                    state
                        .model
                        .handle_event(CompositorEvent::OutputRemoved { output });
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_shm::WlShm, ()> for ClientState {
    fn event(
        state: &mut Self,
        _proxy: &wl_shm::WlShm,
        event: wl_shm::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        if let wl_shm::Event::Format {
            format: WEnum::Value(format),
        } = event
        {
            state.shm_formats.push(format);
        }
    }
}

impl Dispatch<wl_output::WlOutput, OutputUdata> for ClientState {
    fn event(
        state: &mut Self,
        _proxy: &wl_output::WlOutput,
        event: wl_output::Event,
        data: &OutputUdata,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        let output = data.0;
        match event {
            wl_output::Event::Geometry {
                x,
                y,
                physical_width,
                physical_height,
                subpixel: _,
                make,
                model,
                transform,
            } => {
                let transform = match transform {
                    WEnum::Value(value) => value as u32,
                    WEnum::Unknown(value) => value,
                };
                state
                    .model
                    .handle_event(CompositorEvent::OutputPosition { output, x, y });
                state.model.handle_event(CompositorEvent::OutputGeometry {
                    output,
                    make,
                    model,
                    transform,
                });
                if physical_width > 0 && physical_height > 0 {
                    state
                        .model
                        .handle_event(CompositorEvent::OutputPhysicalSize {
                            output,
                            width: physical_width,
                            height: physical_height,
                        });
                }
            }
            wl_output::Event::Mode {
                flags: _,
                width,
                height,
                refresh: _,
            } => {
                if width > 0 && height > 0 {
                    state.model.handle_event(CompositorEvent::OutputMode {
                        output,
                        width,
                        height,
                    });
                }
            }
            wl_output::Event::Done => {
                state
                    .model
                    .handle_event(CompositorEvent::OutputDone { output });
            }
            wl_output::Event::Scale { factor } => {
                state
                    .model
                    .handle_event(CompositorEvent::OutputScale { output, factor });
            }
            wl_output::Event::Name { name } => {
                state
                    .model
                    .handle_event(CompositorEvent::OutputName { output, name });
            }
            wl_output::Event::Description { description } => {
                state
                    .model
                    .handle_event(CompositorEvent::OutputDescription {
                        output,
                        description,
                    });
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for ClientState {
    fn event(
        state: &mut Self,
        seat: &wl_seat::WlSeat,
        event: wl_seat::Event,
        _data: &(),
        _conn: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            wl_seat::Event::Capabilities {
                capabilities: WEnum::Value(capabilities),
            } => {
                let runtime = state
                    .seats
                    .entry(seat.id())
                    .or_insert_with(SeatRuntime::new);
                if capabilities.contains(wl_seat::Capability::Keyboard)
                    && runtime.keyboard.is_none()
                {
                    runtime.keyboard = Some(seat.get_keyboard(qh, ()));
                }
                if capabilities.contains(wl_seat::Capability::Pointer) && runtime.pointer.is_none()
                {
                    runtime.pointer = Some(seat.get_pointer(qh, ()));
                }
                if capabilities.contains(wl_seat::Capability::Touch) && runtime.touch.is_none() {
                    runtime.touch = Some(seat.get_touch(qh, ()));
                }
                if state.primary_seat.is_none() {
                    state.primary_seat = Some(seat.clone());
                }
            }
            wl_seat::Event::Name { name } => {
                if let Some(runtime) = state.seats.get_mut(&seat.id()) {
                    runtime.name = Some(name);
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for ClientState {
    fn event(
        state: &mut Self,
        _keyboard: &wl_keyboard::WlKeyboard,
        event: wl_keyboard::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        match event {
            wl_keyboard::Event::Enter {
                serial,
                surface,
                keys: _,
            } => {
                state.last_input_serial = serial;
                if let Some(target) = state.resolve_target(&surface) {
                    state
                        .model
                        .handle_event(CompositorEvent::KeyboardEnter { target });
                }
            }
            wl_keyboard::Event::Leave { serial, surface } => {
                state.last_input_serial = serial;
                if let Some(target) = state.resolve_target(&surface) {
                    state
                        .model
                        .handle_event(CompositorEvent::KeyboardLeave { target });
                }
            }
            wl_keyboard::Event::Key {
                serial,
                time,
                key,
                state: key_state,
            } => {
                state.last_input_serial = serial;
                let key_state = match key_state {
                    WEnum::Value(wl_keyboard::KeyState::Pressed) => KeyState::Pressed,
                    WEnum::Value(_) => KeyState::Released,
                    WEnum::Unknown(value) => KeyState::from_u32(value),
                };
                state.model.handle_event(CompositorEvent::Key {
                    key,
                    state: key_state,
                    time,
                    serial,
                });
            }
            wl_keyboard::Event::Keymap { format, fd, size } => {
                if matches!(format, WEnum::Value(wl_keyboard::KeymapFormat::XkbV1)) {
                    let mut file = File::from(fd);
                    let mut keymap = String::new();
                    if Read::by_ref(&mut file)
                        .take(size.min(8 * 1024 * 1024) as u64)
                        .read_to_string(&mut keymap)
                        .is_ok()
                    {
                        state
                            .model
                            .handle_event(CompositorEvent::KeyboardKeymap { keymap });
                    }
                }
            }
            wl_keyboard::Event::Modifiers {
                serial,
                mods_depressed,
                mods_latched,
                mods_locked,
                group,
            } => {
                state.last_input_serial = serial;
                state
                    .model
                    .handle_event(CompositorEvent::KeyboardModifiers {
                        serial,
                        depressed: mods_depressed,
                        latched: mods_latched,
                        locked: mods_locked,
                        group,
                    });
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_pointer::WlPointer, ()> for ClientState {
    fn event(
        state: &mut Self,
        _pointer: &wl_pointer::WlPointer,
        event: wl_pointer::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        match event {
            wl_pointer::Event::Enter {
                serial,
                surface,
                surface_x,
                surface_y,
            } => {
                state.last_input_serial = serial;
                if let Some(target) = state.resolve_target(&surface) {
                    state.model.handle_event(CompositorEvent::PointerEnter {
                        target,
                        x: surface_x,
                        y: surface_y,
                    });
                }
            }
            wl_pointer::Event::Leave { serial, surface } => {
                state.last_input_serial = serial;
                if let Some(target) = state.resolve_target(&surface) {
                    state
                        .model
                        .handle_event(CompositorEvent::PointerLeave { target });
                }
            }
            wl_pointer::Event::Motion {
                time: _,
                surface_x,
                surface_y,
            } => {
                state.model.handle_event(CompositorEvent::PointerMotion {
                    x: surface_x,
                    y: surface_y,
                });
            }
            wl_pointer::Event::Button {
                serial,
                time,
                button,
                state: button_state,
            } => {
                state.last_input_serial = serial;
                let button_state = match button_state {
                    WEnum::Value(wl_pointer::ButtonState::Pressed) => KeyState::Pressed,
                    WEnum::Value(_) => KeyState::Released,
                    WEnum::Unknown(value) => KeyState::from_u32(value),
                };
                state.model.handle_event(CompositorEvent::PointerButton {
                    button,
                    state: button_state,
                    time,
                    serial,
                });
            }
            wl_pointer::Event::AxisSource { axis_source } => {
                state.axis_source = match axis_source {
                    WEnum::Value(wl_pointer::AxisSource::Wheel) => InputAxisSource::Wheel,
                    WEnum::Value(wl_pointer::AxisSource::Finger) => InputAxisSource::Finger,
                    WEnum::Value(wl_pointer::AxisSource::Continuous) => InputAxisSource::Continuous,
                    WEnum::Value(wl_pointer::AxisSource::WheelTilt) => InputAxisSource::WheelTilt,
                    _ => InputAxisSource::Wheel,
                };
            }
            wl_pointer::Event::AxisDiscrete { axis, discrete } => {
                if let Some(index) = pointer_axis_index(axis) {
                    state.axis_discrete[index] = Some(discrete);
                }
            }
            wl_pointer::Event::Axis { time, axis, value } => {
                if let Some(axis) = map_pointer_axis(axis) {
                    let index = match axis {
                        PointerAxis::VerticalScroll => 0,
                        PointerAxis::HorizontalScroll => 1,
                    };
                    let discrete = state.axis_discrete[index].take();
                    state.model.handle_event(CompositorEvent::PointerAxis {
                        time,
                        axis,
                        value,
                        source: state.axis_source,
                        discrete,
                    });
                }
            }
            wl_pointer::Event::AxisStop { time, axis } => {
                if let Some(axis) = map_pointer_axis(axis) {
                    state
                        .model
                        .handle_event(CompositorEvent::PointerAxisStop { time, axis });
                }
            }
            wl_pointer::Event::Frame => {
                state.model.handle_event(CompositorEvent::PointerFrame);
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_callback::WlCallback, CallbackUdata> for ClientState {
    fn event(
        state: &mut Self,
        _proxy: &wl_callback::WlCallback,
        event: wl_callback::Event,
        data: &CallbackUdata,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        if let wl_callback::Event::Done { callback_data: _ } = event {
            if let Some(live) = state.live.get_mut(&data.surface) {
                live.frame_callback = None;
            }
            state.model.handle_event(CompositorEvent::FrameDone {
                surface: data.surface,
            });
        }
    }
}

impl Dispatch<wl_surface::WlSurface, SurfaceRef> for ClientState {
    fn event(
        state: &mut Self,
        _proxy: &wl_surface::WlSurface,
        event: wl_surface::Event,
        data: &SurfaceRef,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        // Output enter/leave are advisory; preferred buffer scale/transform
        // feed the scale model when available (wl_surface v6).
        match event {
            wl_surface::Event::PreferredBufferScale { factor } => {
                if let SurfaceRef::Surface(surface) = data {
                    state
                        .model
                        .handle_event(CompositorEvent::PreferredBufferScale {
                            surface: *surface,
                            factor,
                        });
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<zwlr_layer_surface_v1::ZwlrLayerSurfaceV1, LayerSurfaceUdata> for ClientState {
    fn event(
        state: &mut Self,
        _proxy: &zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
        event: zwlr_layer_surface_v1::Event,
        data: &LayerSurfaceUdata,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_layer_surface_v1::Event::Configure {
                serial,
                width,
                height,
            } => {
                state.model.handle_event(CompositorEvent::LayerConfigure {
                    surface: data.surface,
                    serial,
                    width,
                    height,
                });
            }
            zwlr_layer_surface_v1::Event::Closed => {
                state.model.handle_event(CompositorEvent::LayerClosed {
                    surface: data.surface,
                });
            }
            _ => {}
        }
    }
}

impl Dispatch<xdg_wm_base::XdgWmBase, ()> for ClientState {
    fn event(
        _state: &mut Self,
        wm_base: &xdg_wm_base::XdgWmBase,
        event: xdg_wm_base::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        if let xdg_wm_base::Event::Ping { serial } = event {
            wm_base.pong(serial);
        }
    }
}

impl Dispatch<xdg_surface::XdgSurface, XdgSurfaceRef> for ClientState {
    fn event(
        state: &mut Self,
        _proxy: &xdg_surface::XdgSurface,
        event: xdg_surface::Event,
        data: &XdgSurfaceRef,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        if let xdg_surface::Event::Configure { serial } = event {
            match data {
                XdgSurfaceRef::Surface(surface) => {
                    state
                        .model
                        .handle_event(CompositorEvent::XdgSurfaceConfigure {
                            surface: *surface,
                            serial,
                        });
                }
                XdgSurfaceRef::Popup(popup) => {
                    state.on_popup_surface_configure(*popup, serial);
                }
            }
        }
    }
}

impl Dispatch<xdg_toplevel::XdgToplevel, ToplevelUdata> for ClientState {
    fn event(
        state: &mut Self,
        _proxy: &xdg_toplevel::XdgToplevel,
        event: xdg_toplevel::Event,
        data: &ToplevelUdata,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        match event {
            xdg_toplevel::Event::Configure {
                width,
                height,
                states: _,
            } => {
                state
                    .model
                    .handle_event(CompositorEvent::XdgToplevelConfigure {
                        surface: data.0,
                        width,
                        height,
                    });
            }
            xdg_toplevel::Event::Close => {
                state
                    .model
                    .handle_event(CompositorEvent::XdgToplevelClose { surface: data.0 });
            }
            _ => {}
        }
    }
}

impl Dispatch<xdg_popup::XdgPopup, PopupUdata> for ClientState {
    fn event(
        state: &mut Self,
        _proxy: &xdg_popup::XdgPopup,
        event: xdg_popup::Event,
        data: &PopupUdata,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        match event {
            xdg_popup::Event::Configure {
                x,
                y,
                width,
                height,
            } => {
                state.on_popup_configure(data.0, x, y, width.max(0) as u32, height.max(0) as u32);
            }
            xdg_popup::Event::PopupDone => {
                state
                    .model
                    .handle_event(CompositorEvent::PopupDone { popup: data.0 });
            }
            xdg_popup::Event::Repositioned { token } => {
                state
                    .model
                    .handle_event(CompositorEvent::PopupRepositioned {
                        popup: data.0,
                        token,
                    });
            }
            _ => {}
        }
    }
}

impl Dispatch<wp_fractional_scale_v1::WpFractionalScaleV1, SurfaceRef> for ClientState {
    fn event(
        state: &mut Self,
        _proxy: &wp_fractional_scale_v1::WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        data: &SurfaceRef,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event {
            if let SurfaceRef::Surface(surface) = data {
                state
                    .model
                    .handle_event(CompositorEvent::FractionalScalePreferred {
                        surface: *surface,
                        numerator: scale,
                    });
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Live session/security protocol dispatch
// ---------------------------------------------------------------------------

delegate_ignore!(wl_data_device_manager::WlDataDeviceManager, ());
delegate_ignore!(
    zwp_primary_selection_device_manager_v1::ZwpPrimarySelectionDeviceManagerV1,
    ()
);
delegate_ignore!(zwp_text_input_manager_v3::ZwpTextInputManagerV3, ());
delegate_ignore!(ext_session_lock_manager_v1::ExtSessionLockManagerV1, ());
delegate_ignore!(zwp_idle_inhibit_manager_v1::ZwpIdleInhibitManagerV1, ());
delegate_ignore!(zwp_idle_inhibitor_v1::ZwpIdleInhibitorV1, ());
delegate_ignore!(ext_idle_notifier_v1::ExtIdleNotifierV1, ());
delegate_ignore!(
    zwp_keyboard_shortcuts_inhibit_manager_v1::ZwpKeyboardShortcutsInhibitManagerV1,
    ()
);
delegate_ignore!(
    ext_background_effect_surface_v1::ExtBackgroundEffectSurfaceV1,
    ()
);
delegate_ignore!(zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1, ());
delegate_ignore!(
    ext_image_copy_capture_manager_v1::ExtImageCopyCaptureManagerV1,
    ()
);
delegate_ignore!(
    ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1,
    ()
);
delegate_ignore!(ext_image_capture_source_v1::ExtImageCaptureSourceV1, ());
delegate_ignore!(ZwpInputMethodManagerV2, ());
delegate_ignore!(HyprlandGlobalShortcutsManagerV1, ());
delegate_ignore!(
    ext_foreign_toplevel_image_capture_source_manager_v1::ExtForeignToplevelImageCaptureSourceManagerV1,
    ()
);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ShortcutUdata(crate::protocols::GlobalShortcutId);

impl Dispatch<ZwpInputMethodV2, ()> for ClientState {
    fn event(
        state: &mut Self,
        _proxy: &ZwpInputMethodV2,
        event: crate::raw::ZwpInputMethodV2Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        use crate::raw::ZwpInputMethodV2Event as Wire;
        match event {
            Wire::Activate => {
                state
                    .model
                    .handle_event(CompositorEvent::InputMethod(InputMethodEvent::Activate));
            }
            Wire::Deactivate => {
                state
                    .model
                    .handle_event(CompositorEvent::InputMethod(InputMethodEvent::Deactivate));
                state.input_method_grab = None;
                state.input_method_popup_rect = None;
            }
            Wire::SurroundingText {
                text,
                cursor,
                anchor,
            } => {
                state.model.handle_event(CompositorEvent::InputMethod(
                    InputMethodEvent::SurroundingText(SurroundingText::new(text, cursor, anchor)),
                ));
            }
            Wire::TextChangeCause { cause } => {
                state.model.handle_event(CompositorEvent::InputMethod(
                    InputMethodEvent::TextChangeCause(TextChangeCause::from_wire(cause)),
                ));
            }
            Wire::ContentType { hint, purpose } => {
                state.model.handle_event(CompositorEvent::InputMethod(
                    InputMethodEvent::ContentType(ImeContentType::new(hint, purpose)),
                ));
            }
            Wire::Done => {
                state.input_method_done_count = state.input_method_done_count.saturating_add(1);
                let serial = state.input_method_done_count;
                state
                    .model
                    .handle_event(CompositorEvent::InputMethod(InputMethodEvent::Done {
                        serial,
                    }));
            }
            Wire::Unavailable => {
                state
                    .model
                    .handle_event(CompositorEvent::InputMethod(InputMethodEvent::Unavailable));
                state.teardown_input_method();
            }
        }
    }
}

impl Dispatch<ZwpInputPopupSurfaceV2, ()> for ClientState {
    fn event(
        state: &mut Self,
        _proxy: &ZwpInputPopupSurfaceV2,
        event: crate::raw::ZwpInputPopupSurfaceV2Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        let crate::raw::ZwpInputPopupSurfaceV2Event::TextInputRectangle {
            x,
            y,
            width,
            height,
        } = event;
        {
            state.input_method_popup_rect = Some((x, y, width, height));
            if let Some(surface) = state.input_popup_surface {
                state
                    .model
                    .input_method_mut()
                    .set_popup_surface(Some(surface));
            }
        }
    }
}

impl Dispatch<ZwpInputMethodKeyboardGrabV2, ()> for ClientState {
    fn event(
        state: &mut Self,
        _proxy: &ZwpInputMethodKeyboardGrabV2,
        event: crate::raw::ZwpInputMethodKeyboardGrabV2Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        use crate::raw::ZwpInputMethodKeyboardGrabV2Event as Wire;
        match event {
            Wire::Keymap { .. } => {
                state.model.input_method_mut().set_keyboard_grabbed(true);
            }
            Wire::Key {
                serial,
                time,
                key,
                state: key_state,
            } => {
                let ks = match key_state {
                    1 => KeyState::Pressed,
                    _ => KeyState::Released,
                };
                state.last_input_serial = serial;
                state.model.handle_event(CompositorEvent::Key {
                    key,
                    state: ks,
                    time,
                    serial,
                });
            }
            Wire::Modifiers {
                serial,
                mods_depressed,
                mods_latched,
                mods_locked,
                group,
            } => {
                state.last_input_serial = serial;
                state
                    .model
                    .handle_event(CompositorEvent::KeyboardModifiers {
                        serial,
                        depressed: mods_depressed,
                        latched: mods_latched,
                        locked: mods_locked,
                        group,
                    });
            }
            Wire::RepeatInfo { .. } => {}
        }
    }
}

impl Dispatch<HyprlandGlobalShortcutV1, ShortcutUdata> for ClientState {
    fn event(
        state: &mut Self,
        _proxy: &HyprlandGlobalShortcutV1,
        event: crate::raw::HyprlandGlobalShortcutV1Event,
        data: &ShortcutUdata,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        let id = data.0;
        let (hi, lo, nsec) = match event {
            crate::raw::HyprlandGlobalShortcutV1Event::Pressed {
                tv_sec_hi,
                tv_sec_lo,
                tv_nsec,
            }
            | crate::raw::HyprlandGlobalShortcutV1Event::Released {
                tv_sec_hi,
                tv_sec_lo,
                tv_nsec,
            } => (tv_sec_hi, tv_sec_lo, tv_nsec),
        };
        let ts = crate::raw::global_shortcut_timestamp_ms(hi, lo, nsec);
        match event {
            crate::raw::HyprlandGlobalShortcutV1Event::Pressed { .. } => {
                let _ = state.protocols.global_shortcuts.bound(id);
                let _ = state.protocols.global_shortcuts.pressed(id, ts);
                let _ = state.protocols.global_shortcuts.activated(id);
            }
            crate::raw::HyprlandGlobalShortcutV1Event::Released { .. } => {
                let _ = state.protocols.global_shortcuts.released(id, ts);
            }
        }
    }
}

impl Dispatch<ext_foreign_toplevel_list_v1::ExtForeignToplevelListV1, ()> for ClientState {
    fn event(
        state: &mut Self,
        _proxy: &ext_foreign_toplevel_list_v1::ExtForeignToplevelListV1,
        event: ext_foreign_toplevel_list_v1::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        match event {
            ext_foreign_toplevel_list_v1::Event::Toplevel { toplevel: handle } => {
                let oid = handle.id();
                state.foreign_toplevel_handles.insert(oid.clone(), handle);
                state.foreign_toplevel_info.entry(oid).or_default();
            }
            ext_foreign_toplevel_list_v1::Event::Finished => {
                for (_, handle) in state.foreign_toplevel_handles.drain() {
                    handle.destroy();
                }
                state.foreign_toplevel_info.clear();
            }
            _ => {}
        }
    }

    event_created_child!(ClientState, ext_foreign_toplevel_list_v1::ExtForeignToplevelListV1, [
        ext_foreign_toplevel_list_v1::EVT_TOPLEVEL_OPCODE => (ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1, ()),
    ]);
}

impl Dispatch<ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1, ()> for ClientState {
    fn event(
        state: &mut Self,
        proxy: &ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1,
        event: ext_foreign_toplevel_handle_v1::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        let oid = proxy.id();
        match event {
            ext_foreign_toplevel_handle_v1::Event::Title { title } => {
                state.foreign_toplevel_info.entry(oid).or_default().title = title;
            }
            ext_foreign_toplevel_handle_v1::Event::AppId { app_id } => {
                state.foreign_toplevel_info.entry(oid).or_default().app_id = app_id;
            }
            ext_foreign_toplevel_handle_v1::Event::Identifier { identifier } => {
                state
                    .foreign_toplevel_info
                    .entry(oid)
                    .or_default()
                    .identifier = identifier;
            }
            ext_foreign_toplevel_handle_v1::Event::Closed => {
                state
                    .foreign_toplevel_info
                    .entry(oid.clone())
                    .or_default()
                    .closed = true;
                state.foreign_toplevel_handles.remove(&oid);
                proxy.destroy();
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_data_device::WlDataDevice, ()> for ClientState {
    fn event(
        state: &mut Self,
        _proxy: &wl_data_device::WlDataDevice,
        event: wl_data_device::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        match event {
            wl_data_device::Event::DataOffer { id } => {
                let offer =
                    state.offer_for_object(id.id(), SelectionKind::Clipboard, OfferProxy::Data(id));
                state
                    .model
                    .handle_event(CompositorEvent::Clipboard(ClipboardEvent::Offer { offer }));
            }
            wl_data_device::Event::Enter {
                serial,
                surface,
                x,
                y,
                id,
            } => {
                let offer = state.allocate_offer_id();
                if let Some(id) = id {
                    state.offer_objects.insert(id.id(), offer);
                    state.offer_proxies.insert(offer, OfferProxy::Data(id));
                }
                state.offer_kinds.insert(offer, SelectionKind::Clipboard);
                let surface_id = match state.resolve_target(&surface) {
                    Some(FocusTarget::Surface(surface)) => surface,
                    Some(FocusTarget::Popup(popup)) => state
                        .model
                        .popup(popup)
                        .map(|popup| popup.parent)
                        .unwrap_or(SurfaceId(0)),
                    None => SurfaceId(0),
                };
                state
                    .model
                    .handle_event(CompositorEvent::Clipboard(ClipboardEvent::DndEnter {
                        offer,
                        surface: surface_id,
                        x,
                        y,
                        serial,
                    }));
            }
            wl_data_device::Event::Motion { time, x, y } => {
                state
                    .model
                    .handle_event(CompositorEvent::Clipboard(ClipboardEvent::DndMotion {
                        x,
                        y,
                        time,
                    }));
            }
            wl_data_device::Event::Leave => {
                state
                    .model
                    .handle_event(CompositorEvent::Clipboard(ClipboardEvent::DndLeave));
            }
            wl_data_device::Event::Drop => {
                state
                    .model
                    .handle_event(CompositorEvent::Clipboard(ClipboardEvent::DndDrop));
            }
            wl_data_device::Event::Selection { id } => {
                let offer = id.map(|offer_proxy| {
                    let id = offer_proxy.id();
                    if let Some(existing) = state.offer_objects.get(&id).copied() {
                        existing
                    } else {
                        state.offer_for_object(
                            id,
                            SelectionKind::Clipboard,
                            OfferProxy::Data(offer_proxy),
                        )
                    }
                });
                state
                    .model
                    .handle_event(CompositorEvent::Clipboard(ClipboardEvent::Selection {
                        selection: SelectionKind::Clipboard,
                        offer,
                    }));
            }
            _ => {}
        }
    }

    event_created_child!(ClientState, wl_data_device::WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (wl_data_offer::WlDataOffer, ()),
    ]);
}

impl Dispatch<wl_data_offer::WlDataOffer, ()> for ClientState {
    fn event(
        state: &mut Self,
        proxy: &wl_data_offer::WlDataOffer,
        event: wl_data_offer::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        let Some(offer) = state.offer_objects.get(&proxy.id()).copied() else {
            return;
        };
        match event {
            wl_data_offer::Event::Offer { mime_type } => {
                state
                    .model
                    .handle_event(CompositorEvent::Clipboard(ClipboardEvent::OfferMime {
                        offer,
                        mime: mime_type,
                    }));
            }
            wl_data_offer::Event::SourceActions { source_actions } => {
                let actions = match source_actions {
                    WEnum::Value(actions) => actions.bits(),
                    WEnum::Unknown(value) => value,
                };
                state.model.handle_event(CompositorEvent::Clipboard(
                    ClipboardEvent::OfferSourceActions {
                        offer,
                        actions: DndAction::from_wire(actions),
                    },
                ));
            }
            _ => {}
        }
    }
}

fn write_source_payload(
    state: &ClientState,
    selection: SelectionKind,
    mime: &str,
    fd: std::os::unix::io::OwnedFd,
) {
    let mut file = File::from(fd);
    if let Some(bytes) = state.model.clipboard().paste(selection, mime) {
        let _ = file.write_all(bytes);
    }
    let _ = file.flush();
}

impl Dispatch<wl_data_source::WlDataSource, DataSourceUdata> for ClientState {
    fn event(
        state: &mut Self,
        _proxy: &wl_data_source::WlDataSource,
        event: wl_data_source::Event,
        data: &DataSourceUdata,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        match event {
            wl_data_source::Event::Send { mime_type, fd } => {
                write_source_payload(state, data.0, &mime_type, fd);
            }
            wl_data_source::Event::Cancelled => {
                if state
                    .data_source
                    .as_ref()
                    .is_some_and(|(selection, _)| *selection == data.0)
                {
                    if let Some((_, source)) = state.data_source.take() {
                        source.destroy();
                    }
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<zwp_primary_selection_device_v1::ZwpPrimarySelectionDeviceV1, ()> for ClientState {
    fn event(
        state: &mut Self,
        _proxy: &zwp_primary_selection_device_v1::ZwpPrimarySelectionDeviceV1,
        event: zwp_primary_selection_device_v1::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        match event {
            zwp_primary_selection_device_v1::Event::DataOffer { offer } => {
                let offer_id = state.offer_for_object(
                    offer.id(),
                    SelectionKind::Primary,
                    OfferProxy::Primary(offer),
                );
                state
                    .model
                    .handle_event(CompositorEvent::Clipboard(ClipboardEvent::Offer {
                        offer: offer_id,
                    }));
            }
            zwp_primary_selection_device_v1::Event::Selection { id } => {
                let offer = id.map(|offer_proxy| {
                    let id = offer_proxy.id();
                    if let Some(existing) = state.offer_objects.get(&id).copied() {
                        existing
                    } else {
                        state.offer_for_object(
                            id,
                            SelectionKind::Primary,
                            OfferProxy::Primary(offer_proxy),
                        )
                    }
                });
                state
                    .model
                    .handle_event(CompositorEvent::Clipboard(ClipboardEvent::Selection {
                        selection: SelectionKind::Primary,
                        offer,
                    }));
            }
            _ => {}
        }
    }

    event_created_child!(ClientState, zwp_primary_selection_device_v1::ZwpPrimarySelectionDeviceV1, [
        zwp_primary_selection_device_v1::EVT_DATA_OFFER_OPCODE => (zwp_primary_selection_offer_v1::ZwpPrimarySelectionOfferV1, ()),
    ]);
}

impl Dispatch<zwp_primary_selection_offer_v1::ZwpPrimarySelectionOfferV1, ()> for ClientState {
    fn event(
        state: &mut Self,
        proxy: &zwp_primary_selection_offer_v1::ZwpPrimarySelectionOfferV1,
        event: zwp_primary_selection_offer_v1::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        let Some(offer) = state.offer_objects.get(&proxy.id()).copied() else {
            return;
        };
        if let zwp_primary_selection_offer_v1::Event::Offer { mime_type } = event {
            state
                .model
                .handle_event(CompositorEvent::Clipboard(ClipboardEvent::OfferMime {
                    offer,
                    mime: mime_type,
                }));
        }
    }
}

impl Dispatch<zwp_primary_selection_source_v1::ZwpPrimarySelectionSourceV1, PrimarySourceUdata>
    for ClientState
{
    fn event(
        state: &mut Self,
        _proxy: &zwp_primary_selection_source_v1::ZwpPrimarySelectionSourceV1,
        event: zwp_primary_selection_source_v1::Event,
        data: &PrimarySourceUdata,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        match event {
            zwp_primary_selection_source_v1::Event::Send { mime_type, fd } => {
                write_source_payload(state, data.0, &mime_type, fd);
            }
            zwp_primary_selection_source_v1::Event::Cancelled => {
                if state
                    .primary_source
                    .as_ref()
                    .is_some_and(|(selection, _)| *selection == data.0)
                {
                    if let Some((_, source)) = state.primary_source.take() {
                        source.destroy();
                    }
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<zwp_text_input_v3::ZwpTextInputV3, ()> for ClientState {
    fn event(
        state: &mut Self,
        _proxy: &zwp_text_input_v3::ZwpTextInputV3,
        event: zwp_text_input_v3::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        let mapped =
            match event {
                zwp_text_input_v3::Event::Enter { surface } => state
                    .resolve_target(&surface)
                    .and_then(|target| match target {
                        FocusTarget::Surface(surface) => Some(TextInputEvent::Enter { surface }),
                        FocusTarget::Popup(popup) => {
                            state.model.popup(popup).map(|popup| TextInputEvent::Enter {
                                surface: popup.parent,
                            })
                        }
                    }),
                zwp_text_input_v3::Event::Leave { surface } => state
                    .resolve_target(&surface)
                    .and_then(|target| match target {
                        FocusTarget::Surface(surface) => Some(TextInputEvent::Leave { surface }),
                        FocusTarget::Popup(popup) => {
                            state.model.popup(popup).map(|popup| TextInputEvent::Leave {
                                surface: popup.parent,
                            })
                        }
                    }),
                zwp_text_input_v3::Event::PreeditString {
                    text,
                    cursor_begin,
                    cursor_end,
                } => Some(TextInputEvent::Preedit {
                    text: text.unwrap_or_default(),
                    cursor_begin: cursor_begin.max(0) as u32,
                    cursor_end: cursor_end.max(0) as u32,
                }),
                zwp_text_input_v3::Event::CommitString { text } => Some(TextInputEvent::Commit {
                    text: text.unwrap_or_default(),
                }),
                zwp_text_input_v3::Event::DeleteSurroundingText {
                    before_length,
                    after_length,
                } => Some(TextInputEvent::DeleteSurrounding {
                    before_length,
                    after_length,
                }),
                zwp_text_input_v3::Event::Done { serial } => Some(TextInputEvent::Done { serial }),
                _ => None,
            };
        if let Some(mapped) = mapped {
            state.model.handle_event(CompositorEvent::TextInput(mapped));
        }
    }
}

impl Dispatch<ext_session_lock_v1::ExtSessionLockV1, ()> for ClientState {
    fn event(
        state: &mut Self,
        _proxy: &ext_session_lock_v1::ExtSessionLockV1,
        event: ext_session_lock_v1::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        match event {
            ext_session_lock_v1::Event::Locked => {
                state.session_lock_acked = true;
                let serial = state.protocols.lock.lock_serial().unwrap_or(1);
                let _ = state.protocols.lock.locked(serial);
            }
            ext_session_lock_v1::Event::Finished => {
                state.protocols.lock.finished();
                if let Some(lock) = state.session_lock.take() {
                    if state.session_lock_acked {
                        lock.unlock_and_destroy();
                    } else {
                        lock.destroy();
                    }
                }
                state.session_lock_acked = false;
            }
            _ => {}
        }
    }
}

impl Dispatch<ext_session_lock_surface_v1::ExtSessionLockSurfaceV1, LockSurfaceUdata>
    for ClientState
{
    fn event(
        state: &mut Self,
        _proxy: &ext_session_lock_surface_v1::ExtSessionLockSurfaceV1,
        event: ext_session_lock_surface_v1::Event,
        data: &LockSurfaceUdata,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        if let ext_session_lock_surface_v1::Event::Configure {
            serial,
            width,
            height,
        } = event
        {
            if state
                .protocols
                .lock
                .configure(data.0, serial, width, height)
                .is_ok()
            {
                let _ = state.protocols.lock.commit(data.0);
            }
        }
    }
}

impl Dispatch<ext_idle_notification_v1::ExtIdleNotificationV1, IdleNotificationUdata>
    for ClientState
{
    fn event(
        state: &mut Self,
        _proxy: &ext_idle_notification_v1::ExtIdleNotificationV1,
        event: ext_idle_notification_v1::Event,
        data: &IdleNotificationUdata,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        match event {
            ext_idle_notification_v1::Event::Idled => {
                state.protocols.idle_monitor.idled(data.0);
            }
            ext_idle_notification_v1::Event::Resumed => {
                state.protocols.idle_monitor.resumed(data.0);
            }
            _ => {}
        }
    }
}

impl
    Dispatch<
        zwp_keyboard_shortcuts_inhibitor_v1::ZwpKeyboardShortcutsInhibitorV1,
        ShortcutInhibitorUdata,
    > for ClientState
{
    fn event(
        state: &mut Self,
        _proxy: &zwp_keyboard_shortcuts_inhibitor_v1::ZwpKeyboardShortcutsInhibitorV1,
        event: zwp_keyboard_shortcuts_inhibitor_v1::Event,
        data: &ShortcutInhibitorUdata,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        match event {
            zwp_keyboard_shortcuts_inhibitor_v1::Event::Active => {
                let _ = state.protocols.shortcut_inhibit.active(data.0);
            }
            zwp_keyboard_shortcuts_inhibitor_v1::Event::Inactive => {
                let _ = state.protocols.shortcut_inhibit.inactive(data.0);
            }
            _ => {}
        }
    }
}

impl Dispatch<ext_background_effect_manager_v1::ExtBackgroundEffectManagerV1, ()> for ClientState {
    fn event(
        state: &mut Self,
        _proxy: &ext_background_effect_manager_v1::ExtBackgroundEffectManagerV1,
        event: ext_background_effect_manager_v1::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        if let ext_background_effect_manager_v1::Event::Capabilities { flags } = event {
            let bits = match flags {
                WEnum::Value(flags) => flags.bits(),
                WEnum::Unknown(value) => value,
            };
            state
                .protocols
                .background_effect
                .set_capabilities(BackgroundEffectCapabilities {
                    blur: bits & 1 != 0,
                });
        }
    }
}

impl Dispatch<zwlr_screencopy_frame_v1::ZwlrScreencopyFrameV1, CaptureUdata> for ClientState {
    fn event(
        state: &mut Self,
        proxy: &zwlr_screencopy_frame_v1::ZwlrScreencopyFrameV1,
        event: zwlr_screencopy_frame_v1::Event,
        data: &CaptureUdata,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        let request = data.0;
        match event {
            zwlr_screencopy_frame_v1::Event::Buffer {
                format,
                width,
                height,
                stride,
            } => {
                let format_u32 = match format {
                    WEnum::Value(format) => u32::from(format),
                    WEnum::Unknown(value) => value,
                };
                let _ = state.protocols.capture.handle_event(CaptureEvent::Buffer {
                    request,
                    width,
                    height,
                    stride,
                    format: format_u32,
                });
                let with_damage = state
                    .protocols
                    .capture
                    .request(request)
                    .map(|request| request.with_damage)
                    .unwrap_or(false);
                if let Some(shm) = state.shm.clone() {
                    if let Ok(buffer) = create_shm_buffer_strided(&shm, _qh, width, height, stride)
                    {
                        if with_damage && proxy.version() >= 2 {
                            proxy.copy_with_damage(&buffer.buffer);
                        } else {
                            proxy.copy(&buffer.buffer);
                        }
                        if let Some(live) = state.capture_live.get_mut(&request) {
                            live.buffer = Some(buffer);
                            live.width = width;
                            live.height = height;
                            live.format = format_u32;
                            live.wlr_copy_sent = true;
                        }
                    }
                }
            }
            zwlr_screencopy_frame_v1::Event::Damage {
                x,
                y,
                width,
                height,
            } => {
                let with_damage = state
                    .protocols
                    .capture
                    .request(request)
                    .map(|request| request.with_damage)
                    .unwrap_or(false);
                if with_damage {
                    let _ = state.protocols.capture.handle_event(CaptureEvent::Damage {
                        request,
                        x: x as i32,
                        y: y as i32,
                        width: width as i32,
                        height: height as i32,
                        timestamp_mhz: 0,
                    });
                }
            }
            zwlr_screencopy_frame_v1::Event::Ready {
                tv_sec_hi,
                tv_sec_lo,
                tv_nsec,
            } => {
                let seconds = ((tv_sec_hi as u64) << 32) | tv_sec_lo as u64;
                let timestamp_mhz = seconds
                    .saturating_mul(1_000_000)
                    .saturating_add((tv_nsec as u64) / 1_000);
                let _ = state.protocols.capture.handle_event(CaptureEvent::Ready {
                    request,
                    timestamp_mhz,
                });
            }
            zwlr_screencopy_frame_v1::Event::Failed => {
                let _ = state.protocols.capture.handle_event(CaptureEvent::Failed {
                    request,
                    reason: "wlr-screencopy frame failed".into(),
                });
            }
            _ => {}
        }
    }
}

impl Dispatch<ext_image_copy_capture_session_v1::ExtImageCopyCaptureSessionV1, CaptureSessionUdata>
    for ClientState
{
    fn event(
        state: &mut Self,
        _proxy: &ext_image_copy_capture_session_v1::ExtImageCopyCaptureSessionV1,
        event: ext_image_copy_capture_session_v1::Event,
        data: &CaptureSessionUdata,
        _conn: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        let request = data.0;
        match event {
            ext_image_copy_capture_session_v1::Event::BufferSize { width, height } => {
                if let Some(live) = state.capture_live.get_mut(&request) {
                    live.session_buffer_size = Some((width, height));
                    live.width = width;
                    live.height = height;
                }
            }
            ext_image_copy_capture_session_v1::Event::ShmFormat { format } => {
                let format_u32 = match format {
                    WEnum::Value(format) => u32::from(format),
                    WEnum::Unknown(value) => value,
                };
                if let Some(live) = state.capture_live.get_mut(&request) {
                    live.session_format = format_u32;
                    live.format = format_u32;
                }
            }
            ext_image_copy_capture_session_v1::Event::Done => {
                let Some(session) = state
                    .capture_live
                    .get(&request)
                    .and_then(|live| live.ext_session.clone())
                else {
                    return;
                };
                let (width, height, format) = state
                    .capture_live
                    .get(&request)
                    .map(|live| (live.width, live.height, live.format))
                    .unwrap_or((0, 0, 0));
                let frame = session.create_frame(qh, CaptureUdata(request));
                if let Some(live) = state.capture_live.get_mut(&request) {
                    live.ext_frame = Some(frame);
                }
                if width > 0 && height > 0 {
                    let _ = state.protocols.capture.handle_event(CaptureEvent::Frame {
                        request,
                        width,
                        height,
                        format,
                        transform: 0,
                        timestamp_mhz: 0,
                    });
                    let _ = state.protocols.capture.attach_buffer(
                        request,
                        width,
                        height,
                        width.saturating_mul(4),
                        format,
                    );
                }
            }
            ext_image_copy_capture_session_v1::Event::Stopped => {
                let _ = state.protocols.capture.handle_event(CaptureEvent::Failed {
                    request,
                    reason: "capture session stopped".into(),
                });
            }
            _ => {}
        }
    }
}

impl Dispatch<ext_image_copy_capture_frame_v1::ExtImageCopyCaptureFrameV1, CaptureUdata>
    for ClientState
{
    fn event(
        state: &mut Self,
        _proxy: &ext_image_copy_capture_frame_v1::ExtImageCopyCaptureFrameV1,
        event: ext_image_copy_capture_frame_v1::Event,
        data: &CaptureUdata,
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        let request = data.0;
        match event {
            ext_image_copy_capture_frame_v1::Event::Ready => {
                let _ = state.protocols.capture.handle_event(CaptureEvent::Ready {
                    request,
                    timestamp_mhz: 0,
                });
            }
            ext_image_copy_capture_frame_v1::Event::Failed { reason } => {
                let reason_text = match reason {
                    WEnum::Value(reason) => match reason {
                        ext_image_copy_capture_frame_v1::FailureReason::Unknown => "unknown",
                        ext_image_copy_capture_frame_v1::FailureReason::BufferConstraints => {
                            "buffer constraints"
                        }
                        ext_image_copy_capture_frame_v1::FailureReason::Stopped => "stopped",
                        _ => "unknown",
                    },
                    WEnum::Unknown(value) => {
                        return {
                            let _ = state.protocols.capture.handle_event(CaptureEvent::Failed {
                                request,
                                reason: format!("capture failed ({value})"),
                            });
                        }
                    }
                };
                let _ = state.protocols.capture.handle_event(CaptureEvent::Failed {
                    request,
                    reason: reason_text.into(),
                });
            }
            ext_image_copy_capture_frame_v1::Event::Damage {
                x,
                y,
                width,
                height,
            } => {
                let with_damage = state
                    .protocols
                    .capture
                    .request(request)
                    .map(|request| request.with_damage)
                    .unwrap_or(false);
                if with_damage {
                    let _ = state.protocols.capture.handle_event(CaptureEvent::Damage {
                        request,
                        x,
                        y,
                        width,
                        height,
                        timestamp_mhz: 0,
                    });
                }
            }
            _ => {}
        }
    }
}

impl Dispatch<ext_workspace_manager_v1::ExtWorkspaceManagerV1, ()> for ClientState {
    fn event(
        state: &mut Self,
        _proxy: &ext_workspace_manager_v1::ExtWorkspaceManagerV1,
        event: ext_workspace_manager_v1::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        match event {
            ext_workspace_manager_v1::Event::WorkspaceGroup { workspace_group } => {
                let id = state.next_group_id;
                state.next_group_id += 1;
                state.workspace_groups.insert(workspace_group.id(), id);
                state.group_proxies.insert(id, workspace_group);
                state.workspaces.groups.push(WorkspaceGroupInfo {
                    id,
                    ..WorkspaceGroupInfo::default()
                });
            }
            ext_workspace_manager_v1::Event::Workspace { workspace } => {
                let id = state.next_workspace_id;
                state.next_workspace_id += 1;
                state.workspace_handles.insert(workspace.id(), id);
                state.workspace_proxies.insert(id, workspace);
                state.workspaces.workspaces.push(WorkspaceInfo {
                    id,
                    ..WorkspaceInfo::default()
                });
            }
            ext_workspace_manager_v1::Event::Finished => {
                state.workspace_manager = None;
            }
            _ => {}
        }
    }

    event_created_child!(ClientState, ext_workspace_manager_v1::ExtWorkspaceManagerV1, [
        ext_workspace_manager_v1::EVT_WORKSPACE_GROUP_OPCODE => (ext_workspace_group_handle_v1::ExtWorkspaceGroupHandleV1, ()),
        ext_workspace_manager_v1::EVT_WORKSPACE_OPCODE => (ext_workspace_handle_v1::ExtWorkspaceHandleV1, ()),
    ]);
}

impl Dispatch<ext_workspace_group_handle_v1::ExtWorkspaceGroupHandleV1, ()> for ClientState {
    fn event(
        state: &mut Self,
        proxy: &ext_workspace_group_handle_v1::ExtWorkspaceGroupHandleV1,
        event: ext_workspace_group_handle_v1::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        let Some(group_id) = state.workspace_groups.get(&proxy.id()).copied() else {
            return;
        };
        match event {
            ext_workspace_group_handle_v1::Event::Capabilities { capabilities } => {
                let bits = match capabilities {
                    WEnum::Value(capabilities) => capabilities.bits(),
                    WEnum::Unknown(value) => value,
                };
                if let Some(group) = state
                    .workspaces
                    .groups
                    .iter_mut()
                    .find(|group| group.id == group_id)
                {
                    group.can_create_workspace = bits & 1 != 0;
                }
            }
            ext_workspace_group_handle_v1::Event::OutputEnter { output } => {
                if let Some(group) = state
                    .workspaces
                    .groups
                    .iter_mut()
                    .find(|group| group.id == group_id)
                {
                    if !group.outputs.contains(&output.id()) {
                        group.outputs.push(output.id());
                    }
                }
            }
            ext_workspace_group_handle_v1::Event::OutputLeave { output } => {
                if let Some(group) = state
                    .workspaces
                    .groups
                    .iter_mut()
                    .find(|group| group.id == group_id)
                {
                    group.outputs.retain(|id| *id != output.id());
                }
            }
            ext_workspace_group_handle_v1::Event::WorkspaceEnter { workspace } => {
                let Some(workspace_id) = state.workspace_handles.get(&workspace.id()).copied()
                else {
                    return;
                };
                if let Some(group) = state
                    .workspaces
                    .groups
                    .iter_mut()
                    .find(|group| group.id == group_id)
                {
                    if !group.workspaces.contains(&workspace_id) {
                        group.workspaces.push(workspace_id);
                    }
                }
                if let Some(workspace) = state
                    .workspaces
                    .workspaces
                    .iter_mut()
                    .find(|workspace| workspace.id == workspace_id)
                {
                    workspace.group = Some(group_id);
                }
            }
            ext_workspace_group_handle_v1::Event::WorkspaceLeave { workspace } => {
                let Some(workspace_id) = state.workspace_handles.get(&workspace.id()).copied()
                else {
                    return;
                };
                if let Some(group) = state
                    .workspaces
                    .groups
                    .iter_mut()
                    .find(|group| group.id == group_id)
                {
                    group.workspaces.retain(|id| *id != workspace_id);
                }
                if let Some(workspace) = state
                    .workspaces
                    .workspaces
                    .iter_mut()
                    .find(|workspace| workspace.id == workspace_id)
                {
                    if workspace.group == Some(group_id) {
                        workspace.group = None;
                    }
                }
            }
            ext_workspace_group_handle_v1::Event::Removed => {
                state.workspace_groups.remove(&proxy.id());
                state.group_proxies.remove(&group_id);
                state.workspaces.groups.retain(|group| group.id != group_id);
                proxy.destroy();
            }
            _ => {}
        }
    }
}

impl Dispatch<ext_workspace_handle_v1::ExtWorkspaceHandleV1, ()> for ClientState {
    fn event(
        state: &mut Self,
        proxy: &ext_workspace_handle_v1::ExtWorkspaceHandleV1,
        event: ext_workspace_handle_v1::Event,
        _data: &(),
        _conn: &Connection,
        _qh: &QueueHandle<Self>,
    ) {
        let Some(workspace_id) = state.workspace_handles.get(&proxy.id()).copied() else {
            return;
        };
        match event {
            ext_workspace_handle_v1::Event::Name { name } => {
                if let Some(workspace) = state
                    .workspaces
                    .workspaces
                    .iter_mut()
                    .find(|workspace| workspace.id == workspace_id)
                {
                    workspace.name = name;
                }
            }
            ext_workspace_handle_v1::Event::Coordinates { coordinates } => {
                if let Some(workspace) = state
                    .workspaces
                    .workspaces
                    .iter_mut()
                    .find(|workspace| workspace.id == workspace_id)
                {
                    workspace.coordinates = coordinates;
                }
            }
            ext_workspace_handle_v1::Event::State { state: flags } => {
                let bits = match flags {
                    WEnum::Value(flags) => flags.bits(),
                    WEnum::Unknown(value) => value,
                };
                if let Some(workspace) = state
                    .workspaces
                    .workspaces
                    .iter_mut()
                    .find(|workspace| workspace.id == workspace_id)
                {
                    workspace.active = bits & 1 != 0;
                    workspace.urgent = bits & 2 != 0;
                    workspace.hidden = bits & 4 != 0;
                }
            }
            ext_workspace_handle_v1::Event::Removed => {
                state.workspace_handles.remove(&proxy.id());
                state.workspace_proxies.remove(&workspace_id);
                state
                    .workspaces
                    .workspaces
                    .retain(|workspace| workspace.id != workspace_id);
                for group in &mut state.workspaces.groups {
                    group.workspaces.retain(|id| *id != workspace_id);
                }
                proxy.destroy();
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn client_state_starts_headless_without_capabilities() {
        // Constructing ClientState never opens a socket or touches Wayland.
        let state = ClientState::new();
        assert_eq!(
            state.capabilities(),
            SurfaceCapabilities {
                layer_shell: false,
                xdg_shell: false,
                fractional_scale: false,
                viewporter: false,
                shm: false,
                seat: false,
                outputs: 0,
                layer_shell_version: 0,
                data_device: false,
                primary_selection: false,
                text_input: false,
                input_method: false,
                global_shortcuts_hyprland: false,
                foreign_toplevel_list: false,
                session_lock: false,
                screencopy: false,
                image_copy_capture: false,
                idle_inhibit: false,
                idle_notify: false,
                shortcuts_inhibit: false,
                background_effect: false,
                workspace: false,
            }
        );
        assert!(state.model.active_surfaces().next().is_none());
        assert!(state.shm_formats.is_empty());
        assert_eq!(state.last_input_serial, 0);
    }

    #[test]
    fn anchor_bits_match_layer_shell_wire_values() {
        assert_eq!(anchor_bits(Anchors::NONE).bits(), 0);
        assert_eq!(anchor_bits(Anchors::TOP).bits(), 1);
        assert_eq!(anchor_bits(Anchors::BOTTOM).bits(), 2);
        assert_eq!(anchor_bits(Anchors::LEFT).bits(), 4);
        assert_eq!(anchor_bits(Anchors::RIGHT).bits(), 8);
        assert_eq!(anchor_bits(Anchors::ALL).bits(), 15);
        assert_eq!(anchor_bits(Anchors::TOP | Anchors::RIGHT).bits(), 1 | 8);
    }

    #[test]
    fn keyboard_mode_degrades_on_pre_v4_layer_shell() {
        use zwlr_layer_surface_v1::KeyboardInteractivity as Wire;
        assert_eq!(
            keyboard_mode(KeyboardInteractivity::None, 4),
            Some(Wire::None)
        );
        assert_eq!(
            keyboard_mode(KeyboardInteractivity::Exclusive, 1),
            Some(Wire::Exclusive)
        );
        assert_eq!(
            keyboard_mode(KeyboardInteractivity::OnDemand, 4),
            Some(Wire::OnDemand)
        );
        assert_eq!(
            keyboard_mode(KeyboardInteractivity::OnDemand, 3),
            Some(Wire::None)
        );
    }

    #[test]
    fn memfd_shm_backing_can_be_sized_without_a_session() {
        let file = create_memfd().unwrap();
        file.set_len(4096).unwrap();
        assert_eq!(file.metadata().unwrap().len(), 4096);
    }

    #[test]
    fn client_error_messages_are_descriptive() {
        let err = ClientError::MissingGlobal("zwlr_layer_shell_v1");
        assert!(err.to_string().contains("zwlr_layer_shell_v1"));
        let err = ClientError::InvalidBufferSize(0, 32);
        assert!(err.to_string().contains("0x32"));
    }
}
