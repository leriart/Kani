//! Raw window/display handles for `wgpu` surface creation.
//!
//! The handle exposes the underlying libwayland `wl_surface*` and
//! `wl_display*` pointers through `raw-window-handle` 0.6 so
//! `kani-render` can create a `wgpu::Surface` without linking Qt or QRhi.

use std::ffi::c_void;
use std::ptr::NonNull;

use raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawDisplayHandle,
    RawWindowHandle, WaylandDisplayHandle, WaylandWindowHandle, WindowHandle,
};
use wayland_client::protocol::{wl_display, wl_surface};
use wayland_client::Proxy;

/// Raw Wayland pointers used by the `raw-window-handle` implementations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct RawWaylandHandles {
    pub surface: NonNull<c_void>,
    pub display: NonNull<c_void>,
}

impl RawWaylandHandles {
    fn raw_window(&self) -> RawWindowHandle {
        RawWindowHandle::Wayland(WaylandWindowHandle::new(self.surface))
    }

    fn raw_display(&self) -> RawDisplayHandle {
        RawDisplayHandle::Wayland(WaylandDisplayHandle::new(self.display))
    }
}

impl HasWindowHandle for RawWaylandHandles {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        let raw = self.raw_window();
        // SAFETY: the pointers come from live wl_surface/wl_display proxies
        // whose lifetime is tied to this handle (or the owning client).
        Ok(unsafe { WindowHandle::borrow_raw(raw) })
    }
}

impl HasDisplayHandle for RawWaylandHandles {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        let raw = self.raw_display();
        // SAFETY: same as `window_handle`.
        Ok(unsafe { DisplayHandle::borrow_raw(raw) })
    }
}

/// Live handle to a Wayland surface, implementing `raw-window-handle` 0.6.
///
/// The handle keeps the `wl_surface` and `wl_display` proxies alive; the raw
/// pointers become unavailable (`HandleError::Unavailable`) once the surface
/// proxy has been destroyed.
#[derive(Clone)]
pub struct SurfaceHandle {
    surface: wl_surface::WlSurface,
    display: wl_display::WlDisplay,
}

impl std::fmt::Debug for SurfaceHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SurfaceHandle")
            .field("surface_id", &self.surface.id())
            .field("display_id", &self.display.id())
            .finish()
    }
}

impl SurfaceHandle {
    /// Build a handle from live wl_surface/wl_display proxies.
    pub(crate) fn new(surface: wl_surface::WlSurface, display: wl_display::WlDisplay) -> Self {
        Self {
            surface,
            display,
        }
    }

    /// Borrow the underlying `wl_surface` proxy.
    pub fn wl_surface(&self) -> &wl_surface::WlSurface {
        &self.surface
    }

    /// Borrow the underlying `wl_display` proxy.
    pub fn wl_display(&self) -> &wl_display::WlDisplay {
        &self.display
    }

    fn raw_handles(&self) -> Option<RawWaylandHandles> {
        if !self.surface.is_alive() || !self.display.is_alive() {
            return None;
        }
        let surface_ptr = self.surface.id().as_ptr();
        let display_ptr = self.display.id().as_ptr();
        let surface = NonNull::new(surface_ptr.cast::<c_void>())?;
        let display = NonNull::new(display_ptr.cast::<c_void>())?;
        Some(RawWaylandHandles { surface, display })
    }

    /// Raw `wl_surface*` pointer, if the proxy is still alive.
    pub fn wl_surface_ptr(&self) -> Option<NonNull<c_void>> {
        self.raw_handles().map(|h| h.surface)
    }

    /// Raw `wl_display*` pointer, if the display is still alive.
    pub fn wl_display_ptr(&self) -> Option<NonNull<c_void>> {
        self.raw_handles().map(|h| h.display)
    }
}

impl HasWindowHandle for SurfaceHandle {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        match self.raw_handles() {
            Some(handles) => {
                // SAFETY: the pointers are valid while the stored proxies are
                // alive and were checked by `raw_handles`.
                Ok(unsafe { WindowHandle::borrow_raw(handles.raw_window()) })
            }
            None => Err(HandleError::Unavailable),
        }
    }
}

impl HasDisplayHandle for SurfaceHandle {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        match self.raw_handles() {
            Some(handles) => {
                // SAFETY: same as `window_handle`.
                Ok(unsafe { DisplayHandle::borrow_raw(handles.raw_display()) })
            }
            None => Err(HandleError::Unavailable),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_handles_report_wayland_variants() {
        let handles = RawWaylandHandles {
            surface: NonNull::<c_void>::dangling(),
            display: NonNull::<c_void>::dangling(),
        };
        let window = handles.window_handle().unwrap();
        match window.as_raw() {
            RawWindowHandle::Wayland(wayland) => {
                assert_eq!(wayland.surface, NonNull::<c_void>::dangling());
            }
            other => panic!("unexpected raw window handle: {other:?}"),
        }
        let display = handles.display_handle().unwrap();
        match display.as_raw() {
            RawDisplayHandle::Wayland(wayland) => {
                assert_eq!(wayland.display, NonNull::<c_void>::dangling());
            }
            other => panic!("unexpected raw display handle: {other:?}"),
        }
    }

    #[test]
    fn raw_pointers_are_stable_across_calls() {
        let handles = RawWaylandHandles {
            surface: NonNull::<c_void>::dangling(),
            display: NonNull::<c_void>::dangling(),
        };
        let a = handles.window_handle().unwrap().as_raw();
        let b = handles.window_handle().unwrap().as_raw();
        assert_eq!(a, b);
    }
}

#[cfg(test)]
mod auto_traits {
    use super::SurfaceHandle;

    #[test]
    fn surface_handle_is_send_and_sync_for_wgpu() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<SurfaceHandle>();
    }
}
