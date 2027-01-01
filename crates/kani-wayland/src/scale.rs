//! Scale / device-pixel-ratio (DPR) model.
//!
//! Combines the requested base scale, the output's integer scale and the
//! compositor's fractional preferred scale (`wp_fractional_scale_v1`, in
//! units of 1/120) into the values needed to allocate a buffer, set
//! `wl_surface.set_buffer_scale` and drive `wp_viewport.set_destination`.

use crate::spec::ResolvedSpec;

/// Scale state of a single surface.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScaleState {
    /// Requested base scale from [`crate::WindowSpec::scale`].
    pub base_scale: f32,
    /// Integer scale advertised by the bound `wl_output` (always >= 1).
    pub output_scale: i32,
    /// Fractional preferred scale numerator (denominator 120), if the
    /// compositor sent `wp_fractional_scale_v1.preferred_scale`.
    pub fractional: Option<u32>,
    /// Integer `wl_surface.preferred_buffer_scale` hint, if advertised.
    pub preferred_buffer_scale: Option<i32>,
    /// Logical (surface-local) size in pixels.
    pub logical_size: (u32, u32),
}

impl ScaleState {
    /// Create a state from the requested base scale.
    pub fn new(base_scale: f32) -> Self {
        Self {
            base_scale: if base_scale.is_finite() && base_scale > 0.0 {
                base_scale
            } else {
                1.0
            },
            output_scale: 1,
            fractional: None,
            preferred_buffer_scale: None,
            logical_size: (0, 0),
        }
    }

    /// Update from `wl_surface.preferred_buffer_scale`.
    pub fn set_preferred_buffer_scale(&mut self, factor: i32) {
        self.preferred_buffer_scale = if factor > 0 { Some(factor) } else { None };
    }

    /// Effective scale used to size the buffer.
    ///
    /// A fractional preferred scale takes precedence; otherwise the larger of
    /// the requested base scale, the output integer scale and the surface
    /// preferred buffer scale wins.
    pub fn effective_scale(&self) -> f32 {
        if let Some(numerator) = self.fractional {
            if numerator > 0 {
                return numerator as f32 / 120.0;
            }
        }
        let output = self.output_scale.max(1) as f32;
        let preferred = self.preferred_buffer_scale.unwrap_or(1).max(1) as f32;
        self.base_scale.max(output).max(preferred).max(1.0)
    }

    /// True when a fractional scale is active.
    pub fn uses_fractional(&self) -> bool {
        matches!(self.fractional, Some(n) if n > 0)
    }

    /// Integer `wl_surface.set_buffer_scale` value.
    ///
    /// Fractional scales round up so that the buffer has enough pixels; the
    /// viewport then maps the buffer back to the logical size.
    pub fn buffer_scale(&self) -> i32 {
        let effective = self.effective_scale();
        let rounded = if self.uses_fractional() || effective.fract().abs() > 1e-4 {
            effective.ceil()
        } else {
            effective.round()
        };
        rounded.max(1.0) as i32
    }

    /// Physical buffer size in pixels.
    pub fn buffer_size(&self) -> (u32, u32) {
        let scale = self.effective_scale() as f64;
        let axis = |logical: u32| -> u32 {
            if logical == 0 {
                0
            } else {
                ((logical as f64 * scale).round() as u32).max(1)
            }
        };
        (axis(self.logical_size.0), axis(self.logical_size.1))
    }

    /// Destination size for `wp_viewport.set_destination` when a viewport is
    /// needed (fractional scale or non-integer base scale).
    pub fn viewport_destination(&self) -> Option<(i32, i32)> {
        if self.logical_size.0 == 0 || self.logical_size.1 == 0 {
            return None;
        }
        let effective = self.effective_scale();
        let needs_viewport = self.uses_fractional()
            || (effective - self.buffer_scale() as f32).abs() > 1e-4;
        if needs_viewport {
            Some((self.logical_size.0 as i32, self.logical_size.1 as i32))
        } else {
            None
        }
    }

    /// Source rect for `wp_viewport.set_source` when fractional scaling uses
    /// a larger backing buffer than the logical destination. By convention the
    /// whole backing buffer is sampled.
    pub fn viewport_source_size(&self) -> Option<(i32, i32)> {
        if self.viewport_destination().is_none() {
            return None;
        }
        let (w, h) = self.buffer_size();
        if w == 0 || h == 0 {
            None
        } else {
            Some((w as i32, h as i32))
        }
    }

    /// Convert logical surface units to physical buffer pixels.
    pub fn logical_to_physical(&self, logical: f32) -> f32 {
        logical * self.effective_scale()
    }

    /// Convert physical buffer pixels to logical surface units.
    pub fn physical_to_logical(&self, physical: f32) -> f32 {
        physical / self.effective_scale()
    }

    /// Convert a logical point/size to buffer pixels using the rounded buffer
    /// allocation rules.
    pub fn logical_size_to_buffer(&self, logical: (u32, u32)) -> (u32, u32) {
        let scale = self.effective_scale() as f64;
        let axis = |value: u32| -> u32 {
            if value == 0 {
                0
            } else {
                ((value as f64 * scale).round() as u32).max(1)
            }
        };
        (axis(logical.0), axis(logical.1))
    }

    /// Update the compositor's fractional preferred scale.
    ///
    /// A zero numerator clears the fractional override.
    pub fn set_fractional_preferred(&mut self, numerator: u32) {
        self.fractional = if numerator == 0 {
            None
        } else {
            Some(numerator)
        };
    }

    /// Update the output integer scale.
    pub fn set_output_scale(&mut self, factor: i32) {
        self.output_scale = factor.max(1);
    }

    /// Update the logical size.
    pub fn set_logical_size(&mut self, width: u32, height: u32) {
        self.logical_size = (width, height);
    }

    /// Snapshot of derived values for tests and renderer integration.
    pub fn snapshot(&self) -> ScaleSnapshot {
        ScaleSnapshot {
            logical_size: self.logical_size,
            effective_scale: self.effective_scale(),
            buffer_scale: self.buffer_scale(),
            buffer_size: self.buffer_size(),
            viewport_source_size: self.viewport_source_size(),
            viewport_destination: self.viewport_destination(),
            fractional: self.uses_fractional(),
        }
    }
}

/// Derived scale values consumed by the buffer/renderer path.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScaleSnapshot {
    pub logical_size: (u32, u32),
    pub effective_scale: f32,
    pub buffer_scale: i32,
    pub buffer_size: (u32, u32),
    pub viewport_source_size: Option<(i32, i32)>,
    pub viewport_destination: Option<(i32, i32)>,
    pub fractional: bool,
}

/// Rounds a logical size to physical device pixels at `scale`.
///
/// Non-finite or non-positive scales fall back to 1.0. Zero axes stay zero;
/// non-zero axes round up to at least 1 pixel so a buffer is never 0-sized.
pub fn physical_size(logical: (u32, u32), scale: f32) -> (u32, u32) {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let axis = |value: u32| -> u32 {
        if value == 0 {
            0
        } else {
            ((value as f64) * scale as f64).round().max(1.0) as u32
        }
    };
    (axis(logical.0), axis(logical.1))
}

/// Converts a physical pixel size back to logical surface units at `scale`.
pub fn logical_size(physical: (u32, u32), scale: f32) -> (u32, u32) {
    let scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let axis = |value: u32| -> u32 {
        if value == 0 {
            0
        } else {
            ((value as f64) / scale as f64).round().max(1.0) as u32
        }
    };
    (axis(physical.0), axis(physical.1))
}

/// Resolve a layer-shell configure size against the requested spec size.
///
/// A non-zero configure axis is authoritative; a zero configure axis falls
/// back to the requested spec size (which is itself zero when the compositor
/// decided the size).
pub fn configured_size(spec: &ResolvedSpec, configure: (u32, u32)) -> (u32, u32) {
    let axis = |configured: u32, requested: u32| {
        if configured != 0 {
            configured
        } else {
            requested
        }
    };
    (
        axis(configure.0, spec.width),
        axis(configure.1, spec.height),
    )
}

/// Resolve an xdg-toplevel configure size (`0` means client decides).
pub fn xdg_configured_size(spec: &ResolvedSpec, configure: (i32, i32)) -> (u32, u32) {
    let axis = |configured: i32, requested: u32| {
        if configured > 0 {
            configured as u32
        } else {
            requested
        }
    };
    (
        axis(configure.0, spec.width),
        axis(configure.1, spec.height),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spec::WindowSpec;

    #[test]
    fn integer_output_and_base_scale() {
        let mut state = ScaleState::new(1.0);
        state.set_logical_size(100, 32);
        assert_eq!(state.effective_scale(), 1.0);
        assert_eq!(state.buffer_scale(), 1);
        assert_eq!(state.buffer_size(), (100, 32));
        assert_eq!(state.viewport_destination(), None);

        state.set_output_scale(2);
        assert_eq!(state.effective_scale(), 2.0);
        assert_eq!(state.buffer_scale(), 2);
        assert_eq!(state.buffer_size(), (200, 64));
        assert_eq!(state.viewport_destination(), None);
        assert!(!state.uses_fractional());

        // Output scale never drops below 1.
        state.set_output_scale(0);
        assert_eq!(state.output_scale, 1);
        assert_eq!(state.effective_scale(), 1.0);
    }

    #[test]
    fn fractional_scale_takes_precedence() {
        let mut state = ScaleState::new(1.0);
        state.set_output_scale(2);
        state.set_logical_size(101, 33);
        state.set_fractional_preferred(180); // 1.5x
        assert!(state.uses_fractional());
        assert_eq!(state.effective_scale(), 1.5);
        assert_eq!(state.buffer_scale(), 2);
        assert_eq!(state.buffer_size(), (152, 50)); // 151.5 -> 152, 49.5 -> 50
        assert_eq!(state.viewport_destination(), Some((101, 33)));

        let snap = state.snapshot();
        assert!(snap.fractional);
        assert_eq!(snap.buffer_scale, 2);

        // A zero numerator clears the override and falls back to output scale.
        state.set_fractional_preferred(0);
        assert!(!state.uses_fractional());
        assert_eq!(state.effective_scale(), 2.0);
        assert_eq!(state.viewport_destination(), None);
    }

    #[test]
    fn non_integer_base_scale_uses_viewport() {
        let mut state = ScaleState::new(1.25);
        state.set_logical_size(80, 20);
        assert_eq!(state.effective_scale(), 1.25);
        assert_eq!(state.buffer_scale(), 2);
        assert_eq!(state.buffer_size(), (100, 25));
        assert_eq!(state.viewport_destination(), Some((80, 20)));
    }

    #[test]
    fn dpr_125_and_150_physical_logical_roundtrip() {
        assert_eq!(physical_size((101, 33), 1.25), (126, 41));
        assert_eq!(physical_size((101, 33), 1.5), (152, 50));
        assert_eq!(logical_size((126, 41), 1.25), (101, 33));
        assert_eq!(logical_size((152, 50), 1.5), (101, 33));

        let mut state = ScaleState::new(1.25);
        state.set_logical_size(320, 180);
        assert_eq!(state.buffer_size(), (400, 225));
        assert_eq!(state.buffer_scale(), 2);
        assert_eq!(state.viewport_destination(), Some((320, 180)));

        let mut state = ScaleState::new(1.5);
        state.set_logical_size(320, 180);
        assert_eq!(state.buffer_size(), (480, 270));
        assert_eq!(state.buffer_scale(), 2);
        assert_eq!(state.viewport_destination(), Some((320, 180)));
    }

    #[test]
    fn zero_logical_size_has_no_destination() {
        let mut state = ScaleState::new(1.0);
        state.set_fractional_preferred(150);
        state.set_logical_size(0, 0);
        assert_eq!(state.buffer_size(), (0, 0));
        assert_eq!(state.viewport_destination(), None);
    }

    #[test]
    fn configure_falls_back_to_requested_size() {
        let spec = WindowSpec::for_namespace("panel")
            .with_size(1920, 32)
            .with_exclusive_zone(32)
            .resolve()
            .unwrap();
        assert_eq!(configured_size(&spec, (0, 0)), (1920, 32));
        assert_eq!(configured_size(&spec, (2560, 40)), (2560, 40));
        assert_eq!(configured_size(&spec, (0, 40)), (1920, 40));

        let utility = WindowSpec::for_namespace("utility")
            .with_size(320, 200)
            .resolve()
            .unwrap();
        assert_eq!(xdg_configured_size(&utility, (0, 0)), (320, 200));
        assert_eq!(xdg_configured_size(&utility, (640, 0)), (640, 200));
    }
}
