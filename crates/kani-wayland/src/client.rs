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
use std::io::{self, Read};
use std::os::fd::{AsFd, FromRawFd};

use wayland_client::backend::{ObjectId, WaylandError};
use wayland_client::globals::{BindError, GlobalError, GlobalList, GlobalListContents, registry_queue_init};
use wayland_client::protocol::{
    wl_buffer, wl_callback, wl_compositor, wl_keyboard, wl_output, wl_pointer, wl_region,
    wl_registry, wl_seat, wl_shm, wl_shm_pool, wl_surface, wl_touch,
};
use wayland_client::{
    ConnectError, Connection, Dispatch, DispatchError, EventQueue, Proxy, QueueHandle, WEnum,
};
use wayland_protocols::wp::fractional_scale::v1::client::{
    wp_fractional_scale_manager_v1, wp_fractional_scale_v1,
};
use wayland_protocols::wp::viewporter::client::{wp_viewporter, wp_viewport};
use wayland_protocols::xdg::shell::client::{
    xdg_popup, xdg_positioner, xdg_surface, xdg_toplevel, xdg_wm_base,
};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1, zwlr_layer_surface_v1,
};

use crate::handle::SurfaceHandle;
use crate::input::{InputRegion, Rect};
use crate::pointer::{AxisSource as InputAxisSource, PointerAxis, TouchEvent};
use crate::popup::{
    Anchor, ConstraintAdjustment, Gravity, Positioner,
};
use crate::scale::ScaleState;
use crate::spec::{
    Anchors, KeyboardInteractivity, Layer, ResolvedSpec, SurfaceKind, WindowSpec,
};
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
    primary_seat: Option<wl_seat::WlSeat>,
    live: HashMap<SurfaceId, LiveSurface>,
    popups: HashMap<PopupId, LivePopup>,
    wl_targets: HashMap<ObjectId, FocusTarget>,
    last_input_serial: u32,
    pending_redraws: Vec<FrameInfo>,
    axis_source: InputAxisSource,
    axis_discrete: [Option<i32>; 2],
    last_touch_time: u32,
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
            primary_seat: None,
            live: HashMap::new(),
            popups: HashMap::new(),
            wl_targets: HashMap::new(),
            last_input_serial: 0,
            pending_redraws: Vec::new(),
            axis_source: InputAxisSource::Wheel,
            axis_discrete: [None, None],
            last_touch_time: 0,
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
        let proxy = registry.bind::<wl_seat::WlSeat, _, _>(
            name,
            version.min(4).max(1),
            qh,
            (),
        );
        if self.primary_seat.is_none() {
            self.primary_seat = Some(proxy.clone());
        }
        self.seats.insert(proxy.id(), SeatRuntime::new());
    }

    fn bind_initial(
        &mut self,
        globals: &GlobalList,
        qh: &QueueHandle<ClientState>,
    ) -> Result<(), ClientError> {
        for global in globals.contents().clone_list() {
            match global.interface.as_str() {
                "wl_compositor" => {
                    self.compositor = Some(globals.bind::<
                        wl_compositor::WlCompositor,
                        ClientState,
                        _,
                    >(qh, 1..=4, ())?);
                }
                "wl_shm" => {
                    self.shm = Some(globals.bind::<wl_shm::WlShm, ClientState, _>(
                        qh,
                        1..=1,
                        (),
                    )?);
                }
                "zwlr_layer_shell_v1" => {
                    let version = global.version.min(4).max(1);
                    let shell = globals.registry().bind::<
                        zwlr_layer_shell_v1::ZwlrLayerShellV1,
                        _,
                        _,
                    >(global.name, version, qh, ());
                    self.layer_shell = Some(shell);
                    self.layer_shell_version = version;
                }
                "xdg_wm_base" => {
                    self.xdg_wm_base = Some(globals.bind::<
                        xdg_wm_base::XdgWmBase,
                        ClientState,
                        _,
                    >(qh, 1..=6, ())?);
                }
                "wp_fractional_scale_manager_v1" => {
                    self.fractional_manager = Some(globals.bind::<
                        wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1,
                        ClientState,
                        _,
                    >(qh, 1..=1, ())?);
                }
                "wp_viewporter" => {
                    self.viewporter = Some(globals.bind::<
                        wp_viewporter::WpViewporter,
                        ClientState,
                        _,
                    >(qh, 1..=1, ())?);
                }
                "wl_output" => {
                    self.bind_output(globals.registry(), global.name, global.version, qh);
                }
                "wl_seat" => {
                    self.bind_seat(globals.registry(), global.name, global.version, qh);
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
        Ok(())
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
            .field("active_surfaces", &self.state.model.active_surfaces().count())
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

    pub fn capabilities(&self) -> SurfaceCapabilities {
        self.state.capabilities()
    }

    /// Shared memory formats advertised by the compositor.
    pub fn shm_formats(&self) -> &[wl_shm::Format] {
        &self.state.shm_formats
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
    pub fn reload_surface(
        &mut self,
        id: SurfaceId,
        spec: WindowSpec,
    ) -> Result<(), ClientError> {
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
        Ok(count)
    }

    /// Block until the compositor answers a sync request and dispatch all
    /// pending events.
    pub fn roundtrip(&mut self) -> Result<(), ClientError> {
        self.event_queue.roundtrip(&mut self.state)?;
        self.apply_actions()?;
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
            if actions.is_empty() {
                break;
            }
            for action in actions {
                self.apply_action(action)?;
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
            // Input/IME/clipboard actions are consumed by the headless model
            // and future protocol adapters; the minimal live client ignores
            // them until the corresponding globals are bound.
            Action::PointerFrame(_)
            | Action::TouchFrame(_)
            | Action::TextInputRequest(_)
            | Action::TextInputEdit(_)
            | Action::InputMethodRequest(_)
            | Action::ClipboardRequest(_)
            | Action::ClipboardSelectionChanged { .. } => {}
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
                    (surface.resolved.width.max(1), surface.resolved.height.max(1))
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
                let xdg = wm_base.get_xdg_surface(
                    &wl_surface,
                    &self.qh,
                    XdgSurfaceRef::Surface(surface),
                );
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
        self.state.wl_targets.insert(
            wl_surface.id(),
            FocusTarget::Surface(surface),
        );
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
        let xdg_surface = wm_base.get_xdg_surface(
            &wl_surface,
            &self.qh,
            XdgSurfaceRef::Popup(popup),
        );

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
        let xdg_popup = xdg_surface.get_popup(
            xdg_parent,
            &positioner,
            &self.qh,
            PopupUdata(popup),
        );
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
                        live.wl_surface
                            .damage_buffer(0, 0, buffer.width as i32, buffer.height as i32);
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
    positioner.set_size(
        spec.size.0.max(1) as i32,
        spec.size.1.max(1) as i32,
    );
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
                    state.model.handle_event(CompositorEvent::Touch(TouchEvent::Down {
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
                state.model.handle_event(CompositorEvent::Touch(TouchEvent::Up {
                    id,
                    time,
                    serial,
                }));
            }
            wl_touch::Event::Motion { time, id, x, y } => {
                state.last_touch_time = time;
                state.model.handle_event(CompositorEvent::Touch(TouchEvent::Motion {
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
        KeyboardInteractivity::None => {
            Some(zwlr_layer_surface_v1::KeyboardInteractivity::None)
        }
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

fn create_memfd() -> io::Result<File> {
    let name = CString::new("kani-wayland-shm").expect("static name has no NUL");
    let fd = unsafe { libc::memfd_create(name.as_ptr(), libc::MFD_CLOEXEC) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(unsafe { File::from_raw_fd(fd) })
}

fn create_shm_buffer(
    shm: &wl_shm::WlShm,
    qh: &QueueHandle<ClientState>,
    width: u32,
    height: u32,
) -> Result<ShmBuffer, ClientError> {
    if width == 0 || height == 0 {
        return Err(ClientError::InvalidBufferSize(width, height));
    }
    let width_i32 = i32::try_from(width)
        .map_err(|_| ClientError::InvalidBufferSize(width, height))?;
    let height_i32 = i32::try_from(height)
        .map_err(|_| ClientError::InvalidBufferSize(width, height))?;
    let stride = width_i32
        .checked_mul(4)
        .ok_or(ClientError::InvalidBufferSize(width, height))?;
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
                state.model.handle_event(CompositorEvent::OutputPosition {
                    output,
                    x,
                    y,
                });
                state.model.handle_event(CompositorEvent::OutputGeometry {
                    output,
                    make,
                    model,
                    transform,
                });
                if physical_width > 0 && physical_height > 0 {
                    state.model.handle_event(CompositorEvent::OutputPhysicalSize {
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
                state.model.handle_event(CompositorEvent::OutputDescription {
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
                if capabilities.contains(wl_seat::Capability::Pointer)
                    && runtime.pointer.is_none()
                {
                    runtime.pointer = Some(seat.get_pointer(qh, ()));
                }
                if capabilities.contains(wl_seat::Capability::Touch)
                    && runtime.touch.is_none()
                {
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
                    if file
                        .by_ref()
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
                state.model.handle_event(CompositorEvent::KeyboardModifiers {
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
                    WEnum::Value(wl_pointer::AxisSource::Continuous) => {
                        InputAxisSource::Continuous
                    }
                    WEnum::Value(wl_pointer::AxisSource::WheelTilt) => InputAxisSource::WheelTilt,
                    _ => InputAxisSource::Wheel,
                };
            }
            wl_pointer::Event::AxisDiscrete { axis, discrete } => {
                if let Some(index) = pointer_axis_index(axis) {
                    state.axis_discrete[index] = Some(discrete);
                }
            }
            wl_pointer::Event::Axis {
                time,
                axis,
                value,
            } => {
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
            state
                .model
                .handle_event(CompositorEvent::FrameDone {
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
                state
                    .model
                    .handle_event(CompositorEvent::LayerClosed {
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
                state.on_popup_configure(
                    data.0,
                    x,
                    y,
                    width.max(0) as u32,
                    height.max(0) as u32,
                );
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
        assert_eq!(
            anchor_bits(Anchors::TOP | Anchors::RIGHT).bits(),
            1 | 8
        );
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
