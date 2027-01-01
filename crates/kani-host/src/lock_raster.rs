//! CPU rasterizer for `WlSessionLockSurface` QML scenes.
//!
//! Live lock surfaces are plain `wl_surface`s with an `ext_session_lock`
//! role: they have no wgpu `SurfaceHandle`, so the GPU renderer cannot
//! present into them. This module flattens a `kani-render::Scene` (the same
//! snapshot the frontend builds for normal windows) into
//! [`kani_wayland::LockSurfaceContent`] filled rectangles by sampling each
//! `Rect` node's color/gradient at pixel centers, so the lock screen shows
//! the actual QML content (at minimum the surface `color` plus solid rects)
//! instead of a blank host buffer.
//!
//! Limits (explicit): text, images, shaders, video and complex paths are
//! skipped in this fallback; the GPU path remains the full-fidelity renderer
//! for regular windows. Rects with gradients are sampled per-pixel into
//! 1x1 rects only when the gradient is non-trivial; solid rects stay single
//! entries.

use kani_render::scene::{Affine2D, NodeKind, ResolvedNode};
use kani_render::{Color, Gradient, Scene};
use kani_wayland::LockSurfaceContent;

/// Convert a scene into staged lock content at `width`x`height` logical size.
/// `background` is the QML surface `color` (RGBA8).
pub fn scene_to_lock_content(
    scene: &Scene,
    width: u32,
    height: u32,
    background: Option<[u8; 4]>,
) -> LockSurfaceContent {
    let mut content = LockSurfaceContent::new(background);
    if width == 0 || height == 0 {
        return content;
    }
    for node in &scene.resolve() {
        if node.opacity <= 0.0 {
            continue;
        }
        match node.kind {
            NodeKind::Rect {
                color, gradient, ..
            } => {
                paint_rect(&mut content, node, *color, gradient.as_ref(), width, height);
            }
            NodeKind::Image { .. }
            | NodeKind::Text { .. }
            | NodeKind::Shader { .. }
            | NodeKind::Video { .. }
            | NodeKind::Shape { .. }
            | NodeKind::Group => {
                // CPU lock fallback: only solid/gradient rects are rasterized.
                // Text/images/shaders need font/texture pipelines owned by the
                // GPU renderer; they are omitted here rather than faked.
            }
        }
    }
    content
}

fn paint_rect(
    content: &mut LockSurfaceContent,
    node: &ResolvedNode<'_>,
    color: Color,
    gradient: Option<&Gradient>,
    width: u32,
    height: u32,
) {
    let (x0, y0, w, h) = local_bounds(node);
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let opacity = node.opacity.clamp(0.0, 1.0);
    let has_gradient = gradient.map(|g| g.stop_count() > 1).unwrap_or(false);
    if !has_gradient {
        let rgba = with_opacity(color.to_rgba8(), opacity);
        if rgba[3] == 0 {
            return;
        }
        push_clipped(content, x0, y0, w, h, rgba, width, height, node);
        return;
    }
    // Gradient: sample per pixel row/column into 1px rects (bounded work:
    // lock surfaces are output-sized; cap the sampling grid).
    let grad = gradient.unwrap();
    let sx0 = x0.floor().max(0.0) as i32;
    let sy0 = y0.floor().max(0.0) as i32;
    let sx1 = (x0 + w).ceil().min(width as f32) as i32;
    let sy1 = (y0 + h).ceil().min(height as f32) as i32;
    let step_x = ((sx1 - sx0) as f32 / 256.0).max(1.0).ceil() as i32;
    let step_y = ((sy1 - sy0) as f32 / 256.0).max(1.0).ceil() as i32;
    for yy in (sy0..sy1).step_by(step_y.max(1) as usize) {
        for xx in (sx0..sx1).step_by(step_x.max(1) as usize) {
            let (lx, ly) = inverse_map(node.transform, [xx as f32 + 0.5, yy as f32 + 0.5]);
            let t = gradient_t(grad, lx, ly, w, h);
            let c = grad.sample(t);
            let rgba = with_opacity(c.to_rgba8(), opacity);
            if rgba[3] == 0 {
                continue;
            }
            content.push_rect(
                xx,
                yy,
                step_x.min(sx1 - xx).max(1) as u32,
                step_y.min(sy1 - yy).max(1) as u32,
                rgba,
            );
        }
    }
}

fn push_clipped(
    content: &mut LockSurfaceContent,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    rgba: [u8; 4],
    width: u32,
    height: u32,
    node: &ResolvedNode<'_>,
) {
    // Clip against node clip + surface bounds.
    let mut rx = x;
    let mut ry = y;
    let mut rw = w;
    let mut rh = h;
    if let Some(clip) = node.clip {
        let cx0 = clip.x.max(rx);
        let cy0 = clip.y.max(ry);
        let cx1 = (clip.x + clip.width).min(rx + rw);
        let cy1 = (clip.y + clip.height).min(ry + rh);
        if cx1 <= cx0 || cy1 <= cy0 {
            return;
        }
        rw = cx1 - cx0;
        rh = cy1 - cy0;
        rx = cx0;
        ry = cy0;
    }
    let ix = rx.floor().max(0.0) as i32;
    let iy = ry.floor().max(0.0) as i32;
    let ix1 = (rx + rw).ceil().min(width as f32) as i32;
    let iy1 = (ry + rh).ceil().min(height as f32) as i32;
    if ix1 <= ix || iy1 <= iy {
        return;
    }
    content.push_rect(ix, iy, (ix1 - ix) as u32, (iy1 - iy) as u32, rgba);
}

/// World-space axis-aligned bounds of the node rect `(0,0,size)`.
fn local_bounds(node: &ResolvedNode<'_>) -> (f32, f32, f32, f32) {
    let [w, h] = node.size;
    if w <= 0.0 || h <= 0.0 {
        return (0.0, 0.0, 0.0, 0.0);
    }
    let corners = [
        node.transform.transform_point([0.0, 0.0]),
        node.transform.transform_point([w, 0.0]),
        node.transform.transform_point([0.0, h]),
        node.transform.transform_point([w, h]),
    ];
    let min_x = corners.iter().map(|p| p[0]).fold(f32::INFINITY, f32::min);
    let min_y = corners.iter().map(|p| p[1]).fold(f32::INFINITY, f32::min);
    let max_x = corners
        .iter()
        .map(|p| p[0])
        .fold(f32::NEG_INFINITY, f32::max);
    let max_y = corners
        .iter()
        .map(|p| p[1])
        .fold(f32::NEG_INFINITY, f32::max);
    (min_x, min_y, max_x - min_x, max_y - min_y)
}

fn with_opacity(rgba: [u8; 4], opacity: f32) -> [u8; 4] {
    let a = (rgba[3] as f32 * opacity.clamp(0.0, 1.0)).round() as u8;
    [rgba[0], rgba[1], rgba[2], a]
}

fn gradient_t(grad: &Gradient, lx: f32, ly: f32, _w: f32, _h: f32) -> f32 {
    match grad {
        Gradient::Linear { start, end, .. } => {
            let dx = end[0] - start[0];
            let dy = end[1] - start[1];
            let len2 = dx * dx + dy * dy;
            if len2 <= f32::EPSILON {
                return 0.0;
            }
            (((lx - start[0]) * dx + (ly - start[1]) * dy) / len2).clamp(0.0, 1.0)
        }
        Gradient::Radial { .. } => grad.radial_t([lx, ly]),
    }
}

fn inverse_map(m: Affine2D, p: [f32; 2]) -> (f32, f32) {
    let det = m.m00 * m.m11 - m.m01 * m.m10;
    if det.abs() < 1e-9 {
        return (p[0], p[1]);
    }
    let dx = p[0] - m.tx;
    let dy = p[1] - m.ty;
    let lx = (m.m11 * dx - m.m10 * dy) / det;
    let ly = (-m.m01 * dx + m.m00 * dy) / det;
    (lx, ly)
}

/// Build a solid-color lock content (the `WlSessionLockSurface.color` path
/// when no scene snapshot is available).
pub fn solid_lock_content(color: Option<[u8; 4]>) -> LockSurfaceContent {
    LockSurfaceContent::new(color)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kani_render::scene::NodeKind;
    use kani_render::Color;

    #[test]
    fn solid_color_and_rect_rasterize() {
        let mut scene = Scene::new();
        let root = scene.push_node(
            None,
            NodeKind::Rect {
                color: Color::new(1.0, 0.0, 0.0, 1.0),
                radius: 0.0,
                border: None,
                gradient: None,
            },
        );
        scene.set_size(root, 100.0, 50.0);
        scene.set_transform(
            root,
            kani_render::scene::Transform {
                translation: [10.0, 20.0],
                scale: [1.0, 1.0],
                rotation: 0.0,
            },
        );
        let content = scene_to_lock_content(&scene, 800, 600, Some([0, 0, 0, 255]));
        assert_eq!(content.color, Some([0, 0, 0, 255]));
        assert_eq!(content.rects.len(), 1);
        let (x, y, w, h, rgba) = content.rects[0];
        assert_eq!((x, y, w, h), (10, 20, 100, 50));
        assert_eq!(rgba, [255, 0, 0, 255]);
    }

    #[test]
    fn empty_scene_is_background_only() {
        let scene = Scene::new();
        let content = scene_to_lock_content(&scene, 1920, 1080, None);
        assert!(content.is_blank());
        assert_eq!(content.color, None);
    }

    #[test]
    fn zero_size_surface_skips_paint() {
        let mut scene = Scene::new();
        let root = scene.push_node(
            None,
            NodeKind::Rect {
                color: Color::WHITE,
                radius: 0.0,
                border: None,
                gradient: None,
            },
        );
        scene.set_size(root, 100.0, 100.0);
        let content = scene_to_lock_content(&scene, 0, 0, Some([1, 2, 3, 255]));
        assert!(content.rects.is_empty());
    }
}
