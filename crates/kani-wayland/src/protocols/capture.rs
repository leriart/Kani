//! Pure capture protocol model covering `wlr-screencopy-v1` and
//! `ext-image-copy-capture-v1`.
//!
//! Both protocols expose a request object that produces a frame, a buffer
//! copy request and a `ready`/`failed` completion.  The model keeps the
//! differences explicit via [`CaptureProtocol`] while sharing the frame state
//! machine so tests and host plans can reason about capture lifecycle without
//! a compositor.

use std::collections::BTreeMap;

/// Capture protocol variant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CaptureProtocol {
    /// `zwlr_screencopy_manager_v1`.
    WlrScreencopy,
    /// `ext_image_copy_capture_manager_v1`.
    ExtImageCopy,
}

/// Capture source target.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum CaptureTarget {
    Output(String),
    /// Region in output-local logical coordinates.
    Region {
        output: String,
        x: i32,
        y: i32,
        width: u32,
        height: u32,
    },
    /// Foreign toplevel capture (`ext-image-copy-capture`).
    Toplevel(String),
    /// Pre-created image-capture source (foreign-toplevel source created via
    /// `ext_foreign_toplevel_image_capture_source_manager_v1.create_source`).
    /// `handle` is the `ext_foreign_toplevel_handle_v1` object identity
    /// (protocol id) used to resolve the live proxy at capture time.
    Source {
        handle: u32,
    },
}

impl CaptureTarget {
    pub fn output_name(&self) -> Option<&str> {
        match self {
            CaptureTarget::Output(name) => Some(name),
            CaptureTarget::Region { output, .. } => Some(output),
            CaptureTarget::Toplevel(_) => None,
            CaptureTarget::Source { .. } => None,
        }
    }
}

/// Identifier of a capture request/frame session.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CaptureId(pub u64);

/// Lifecycle of a capture request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CapturePhase {
    /// Request sent; waiting for frame metadata or a wlr buffer event.
    Pending,
    /// Frame metadata is available; client must attach a buffer.
    FrameAvailable,
    /// A buffer was attached/announced for copying.
    BufferAttached,
    /// Frame copy completed (`ready`).
    FrameReady,
    /// Capture failed (`failed`).
    Failed(String),
    /// Frame destroyed/completed.
    Done,
}

impl CapturePhase {
    pub fn is_terminal(&self) -> bool {
        matches!(self, CapturePhase::Failed(_) | CapturePhase::Done)
    }
}

/// Capture frame metadata returned by the compositor.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureFrameInfo {
    pub width: u32,
    pub height: u32,
    pub format: u32,
    pub transform: u32,
    pub timestamp_mhz: u64,
}

/// Buffer geometry attached to a capture.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CaptureBufferInfo {
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub format: u32,
}

/// Damage rectangle reported by `wlr-screencopy.damage` / frame damage.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CaptureDamage {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub timestamp_mhz: u64,
}

/// Events fed into [`CaptureState`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CaptureEvent {
    /// Frame metadata (ext-image-copy-capture frame or equivalent).
    Frame {
        request: CaptureId,
        width: u32,
        height: u32,
        format: u32,
        transform: u32,
        timestamp_mhz: u64,
    },
    /// wlr-screencopy `buffer` event describing available copy size/format.
    Buffer {
        request: CaptureId,
        width: u32,
        height: u32,
        stride: u32,
        format: u32,
    },
    /// Frame copy completed.
    Ready {
        request: CaptureId,
        timestamp_mhz: u64,
    },
    /// Frame copy failed.
    Failed { request: CaptureId, reason: String },
    /// Buffer damage notification.
    Damage {
        request: CaptureId,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        timestamp_mhz: u64,
    },
}

/// Side effects emitted by [`CaptureState`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CaptureAction {
    /// Create the protocol frame request object.
    CreateFrame {
        request: CaptureId,
        protocol: CaptureProtocol,
    },
    /// Create a buffer matching the frame metadata and request the copy.
    CopyBuffer {
        request: CaptureId,
        buffer: CaptureBufferInfo,
    },
    /// Frame completed successfully.
    FrameCompleted {
        request: CaptureId,
        width: u32,
        height: u32,
        timestamp_mhz: u64,
    },
    /// Frame failed.
    FrameFailed { request: CaptureId, reason: String },
    /// Destroy the frame/session object.
    DestroyFrame { request: CaptureId },
}

/// Error from capture operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CaptureError {
    UnknownRequest(CaptureId),
    InvalidState {
        request: CaptureId,
        phase: CapturePhase,
    },
    InvalidBufferSize,
}

impl std::fmt::Display for CaptureError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CaptureError::UnknownRequest(id) => write!(f, "unknown capture request {}", id.0),
            CaptureError::InvalidState { request, phase } => {
                write!(f, "capture request {} is in phase {phase:?}", request.0)
            }
            CaptureError::InvalidBufferSize => write!(f, "capture buffer size must be non-zero"),
        }
    }
}

impl std::error::Error for CaptureError {}

/// One capture request/frame session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaptureRequest {
    pub id: CaptureId,
    pub protocol: CaptureProtocol,
    pub target: CaptureTarget,
    pub overlay_cursor: bool,
    pub with_damage: bool,
    pub phase: CapturePhase,
    pub frame: Option<CaptureFrameInfo>,
    pub buffer: Option<CaptureBufferInfo>,
    pub damages: Vec<CaptureDamage>,
    pub ready_timestamp_mhz: Option<u64>,
}

/// Pure capture manager state.
#[derive(Debug, Clone, Default)]
pub struct CaptureState {
    next_id: u64,
    requests: BTreeMap<CaptureId, CaptureRequest>,
    actions: Vec<CaptureAction>,
    frames_completed: u64,
    frames_failed: u64,
}

impl CaptureState {
    pub fn new() -> Self {
        Self {
            next_id: 1,
            requests: BTreeMap::new(),
            actions: Vec::new(),
            frames_completed: 0,
            frames_failed: 0,
        }
    }

    pub fn requests(&self) -> impl Iterator<Item = &CaptureRequest> {
        self.requests.values()
    }

    pub fn request(&self, id: CaptureId) -> Option<&CaptureRequest> {
        self.requests.get(&id)
    }

    pub fn frames_completed(&self) -> u64 {
        self.frames_completed
    }

    pub fn frames_failed(&self) -> u64 {
        self.frames_failed
    }

    pub fn actions(&self) -> &[CaptureAction] {
        &self.actions
    }

    pub fn take_actions(&mut self) -> Vec<CaptureAction> {
        std::mem::take(&mut self.actions)
    }

    /// Request an output capture (`zwlr_screencopy_manager_v1.capture_output`
    /// or `ext_image_copy_capture_manager_v1.create_session`).
    pub fn capture_output(
        &mut self,
        protocol: CaptureProtocol,
        output: impl Into<String>,
        overlay_cursor: bool,
        with_damage: bool,
    ) -> CaptureId {
        self.create_request(
            protocol,
            CaptureTarget::Output(output.into()),
            overlay_cursor,
            with_damage,
        )
    }

    /// Request a region capture.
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
        self.create_request(
            protocol,
            CaptureTarget::Region {
                output: output.into(),
                x,
                y,
                width,
                height,
            },
            overlay_cursor,
            with_damage,
        )
    }

    /// Request capture from a pre-created foreign-toplevel image source.
    /// `handle` is the `ext_foreign_toplevel_handle_v1` protocol id.
    pub fn capture_source(&mut self, handle: u32, with_damage: bool) -> CaptureId {
        self.create_request(
            CaptureProtocol::ExtImageCopy,
            CaptureTarget::Source { handle },
            false,
            with_damage,
        )
    }

    /// Request a foreign toplevel capture.
    pub fn capture_toplevel(
        &mut self,
        protocol: CaptureProtocol,
        toplevel: impl Into<String>,
        with_damage: bool,
    ) -> CaptureId {
        self.create_request(
            protocol,
            CaptureTarget::Toplevel(toplevel.into()),
            false,
            with_damage,
        )
    }

    fn create_request(
        &mut self,
        protocol: CaptureProtocol,
        target: CaptureTarget,
        overlay_cursor: bool,
        with_damage: bool,
    ) -> CaptureId {
        let id = CaptureId(self.next_id);
        self.next_id += 1;
        self.requests.insert(
            id,
            CaptureRequest {
                id,
                protocol,
                target,
                overlay_cursor,
                with_damage,
                phase: CapturePhase::Pending,
                frame: None,
                buffer: None,
                damages: Vec::new(),
                ready_timestamp_mhz: None,
            },
        );
        self.actions.push(CaptureAction::CreateFrame {
            request: id,
            protocol,
        });
        id
    }

    /// Attach a shm buffer to a wlr-screencopy request (or notify an
    /// ext-image-copy session buffer).
    pub fn attach_buffer(
        &mut self,
        id: CaptureId,
        width: u32,
        height: u32,
        stride: u32,
        format: u32,
    ) -> Result<(), CaptureError> {
        if width == 0 || height == 0 || stride < width.saturating_mul(4) {
            return Err(CaptureError::InvalidBufferSize);
        }
        let request = self
            .requests
            .get_mut(&id)
            .ok_or(CaptureError::UnknownRequest(id))?;
        if !matches!(
            request.phase,
            CapturePhase::Pending | CapturePhase::FrameAvailable
        ) {
            return Err(CaptureError::InvalidState {
                request: id,
                phase: request.phase.clone(),
            });
        }
        let info = CaptureBufferInfo {
            width,
            height,
            stride,
            format,
        };
        request.buffer = Some(info);
        request.phase = CapturePhase::BufferAttached;
        self.actions.push(CaptureAction::CopyBuffer {
            request: id,
            buffer: info,
        });
        Ok(())
    }

    /// Apply a compositor capture event.
    pub fn handle_event(&mut self, event: CaptureEvent) -> Result<(), CaptureError> {
        match event {
            CaptureEvent::Frame {
                request,
                width,
                height,
                format,
                transform,
                timestamp_mhz,
            } => {
                let entry = self
                    .requests
                    .get_mut(&request)
                    .ok_or(CaptureError::UnknownRequest(request))?;
                if entry.phase != CapturePhase::Pending {
                    return Err(CaptureError::InvalidState {
                        request,
                        phase: entry.phase.clone(),
                    });
                }
                entry.frame = Some(CaptureFrameInfo {
                    width,
                    height,
                    format,
                    transform,
                    timestamp_mhz,
                });
                entry.phase = CapturePhase::FrameAvailable;
            }
            CaptureEvent::Buffer {
                request,
                width,
                height,
                stride,
                format,
            } => {
                if width == 0 || height == 0 || stride < width.saturating_mul(4) {
                    return Err(CaptureError::InvalidBufferSize);
                }
                let entry = self
                    .requests
                    .get_mut(&request)
                    .ok_or(CaptureError::UnknownRequest(request))?;
                if entry.phase != CapturePhase::Pending {
                    return Err(CaptureError::InvalidState {
                        request,
                        phase: entry.phase.clone(),
                    });
                }
                entry.frame = Some(CaptureFrameInfo {
                    width,
                    height,
                    format,
                    transform: 0,
                    timestamp_mhz: 0,
                });
                entry.buffer = Some(CaptureBufferInfo {
                    width,
                    height,
                    stride,
                    format,
                });
                entry.phase = CapturePhase::BufferAttached;
            }
            CaptureEvent::Ready {
                request,
                timestamp_mhz,
            } => {
                let (width, height) = {
                    let entry = self
                        .requests
                        .get_mut(&request)
                        .ok_or(CaptureError::UnknownRequest(request))?;
                    if !matches!(
                        entry.phase,
                        CapturePhase::BufferAttached | CapturePhase::FrameAvailable
                    ) {
                        return Err(CaptureError::InvalidState {
                            request,
                            phase: entry.phase.clone(),
                        });
                    }
                    entry.phase = CapturePhase::FrameReady;
                    entry.ready_timestamp_mhz = Some(timestamp_mhz);
                    let (w, h) = entry
                        .frame
                        .as_ref()
                        .map(|f| (f.width, f.height))
                        .unwrap_or((0, 0));
                    (w, h)
                };
                self.frames_completed += 1;
                self.actions.push(CaptureAction::FrameCompleted {
                    request,
                    width,
                    height,
                    timestamp_mhz,
                });
            }
            CaptureEvent::Failed { request, reason } => {
                let entry = self
                    .requests
                    .get_mut(&request)
                    .ok_or(CaptureError::UnknownRequest(request))?;
                entry.phase = CapturePhase::Failed(reason.clone());
                self.frames_failed += 1;
                self.actions
                    .push(CaptureAction::FrameFailed { request, reason });
            }
            CaptureEvent::Damage {
                request,
                x,
                y,
                width,
                height,
                timestamp_mhz,
            } => {
                let entry = self
                    .requests
                    .get_mut(&request)
                    .ok_or(CaptureError::UnknownRequest(request))?;
                if !entry.with_damage {
                    return Err(CaptureError::InvalidState {
                        request,
                        phase: entry.phase.clone(),
                    });
                }
                entry.damages.push(CaptureDamage {
                    x,
                    y,
                    width,
                    height,
                    timestamp_mhz,
                });
            }
        }
        Ok(())
    }

    /// Complete and destroy a capture frame (`frame.destroy`).
    pub fn destroy_request(&mut self, id: CaptureId) -> Result<(), CaptureError> {
        let entry = self
            .requests
            .get_mut(&id)
            .ok_or(CaptureError::UnknownRequest(id))?;
        if entry.phase.is_terminal() {
            return Ok(());
        }
        entry.phase = CapturePhase::Done;
        self.actions
            .push(CaptureAction::DestroyFrame { request: id });
        Ok(())
    }

    /// Remove a completed/cancelled request from the map.
    pub fn remove_request(&mut self, id: CaptureId) -> bool {
        self.requests.remove(&id).is_some()
    }
}
