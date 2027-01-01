// SPDX-License-Identifier: AGPL-3.0-only
//! Headless deterministic tests for kani-canvas.

use std::sync::Arc;

use kani_canvas::{
    Canvas, CanvasCall, CanvasError, CanvasFont, CanvasImage, CanvasImageData, CanvasOutcome,
    CanvasRecorder, CanvasStyle, DiagnosticKind, FillRule, FontStore, GradientId, LineCap,
    LineJoin, Repetition, TextAlign, TextBaseline, TextDirection,
};

fn pixel(img: &CanvasImage, x: u32, y: u32) -> [u8; 4] {
    img.pixel(x, y).expect("pixel in bounds")
}

fn img(canvas: &mut Canvas) -> CanvasImage {
    canvas.to_scene_image().expect("rasterize")
}

fn approx(a: u8, b: u8, tol: u8) -> bool {
    a.abs_diff(b) <= tol
}

fn is_color(px: [u8; 4], expected: [u8; 4], tol: u8) -> bool {
    approx(px[0], expected[0], tol)
        && approx(px[1], expected[1], tol)
        && approx(px[2], expected[2], tol)
        && approx(px[3], expected[3], tol)
}

const RED_PNG: &[u8] = &[
    137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 6,
    0, 0, 0, 31, 21, 196, 137, 0, 0, 0, 13, 73, 68, 65, 84, 120, 156, 99, 248, 207, 192, 240, 31,
    0, 5, 0, 1, 255, 137, 153, 61, 29, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
];

fn solid_image(width: u32, height: u32, color: [u8; 4]) -> CanvasImage {
    let mut image = CanvasImage::new(width, height).unwrap();
    for y in 0..height {
        for x in 0..width {
            image.set_pixel(x, y, color);
        }
    }
    image
}

fn checker_image() -> CanvasImage {
    let mut image = CanvasImage::new(2, 2).unwrap();
    image.set_pixel(0, 0, [255, 0, 0, 255]);
    image.set_pixel(1, 0, [0, 255, 0, 255]);
    image.set_pixel(0, 1, [0, 0, 255, 255]);
    image.set_pixel(1, 1, [255, 255, 255, 255]);
    image
}

#[test]
fn fill_rect_and_transparent_outside() {
    let mut c = Canvas::new(20, 20).unwrap();
    c.set_fill_css("#ff0000");
    c.fill_rect(5.0, 5.0, 10.0, 10.0);
    let image = img(&mut c);
    assert_eq!(image.width, 20);
    assert_eq!(image.height, 20);
    assert_eq!(image.pixels.len(), 20 * 20 * 4);
    assert_eq!(pixel(&image, 5, 5), [255, 0, 0, 255]);
    assert_eq!(pixel(&image, 14, 14), [255, 0, 0, 255]);
    assert_eq!(pixel(&image, 4, 5), [0, 0, 0, 0]);
    assert_eq!(pixel(&image, 15, 14), [0, 0, 0, 0]);
    assert_eq!(pixel(&image, 0, 0), [0, 0, 0, 0]);
}

#[test]
fn clear_rect_ignores_alpha_and_composite() {
    let mut c = Canvas::new(20, 20).unwrap();
    c.set_fill_css("blue");
    c.fill_rect(0.0, 0.0, 20.0, 20.0);
    c.set_global_alpha(0.25);
    c.set_global_composite_operation("destination-over");
    c.clear_rect(5.0, 5.0, 10.0, 10.0);
    let image = img(&mut c);
    assert_eq!(pixel(&image, 10, 10), [0, 0, 0, 0]);
    assert_eq!(pixel(&image, 2, 2), [0, 0, 255, 255]);
}

#[test]
fn fill_triangle_and_path_rule() {
    let mut c = Canvas::new(30, 30).unwrap();
    c.set_fill_css("lime");
    c.begin_path();
    c.move_to(15.0, 2.0);
    c.line_to(28.0, 28.0);
    c.line_to(2.0, 28.0);
    c.close_path();
    c.fill();
    let image = img(&mut c);
    assert_eq!(pixel(&image, 15, 15), [0, 255, 0, 255]);
    assert_eq!(pixel(&image, 2, 2), [0, 0, 0, 0]);
    assert_eq!(pixel(&image, 28, 2), [0, 0, 0, 0]);
}

#[test]
fn nonzero_vs_evenodd_fill_rule() {
    let build = |even_odd: bool| {
        let mut c = Canvas::new(30, 30).unwrap();
        c.set_fill_css("red");
        c.begin_path();
        c.rect(2.0, 2.0, 16.0, 16.0);
        c.rect(10.0, 10.0, 16.0, 16.0);
        if even_odd {
            c.fill_even_odd();
        } else {
            c.fill();
        }
        img(&mut c)
    };
    let nonzero = build(false);
    let evenodd = build(true);
    // Overlap region.
    assert_eq!(pixel(&nonzero, 14, 14)[3], 255);
    assert_eq!(pixel(&evenodd, 14, 14)[3], 0);
    // Non-overlapping parts stay filled in both.
    assert_eq!(pixel(&nonzero, 5, 5)[3], 255);
    assert_eq!(pixel(&evenodd, 5, 5)[3], 255);
    assert_eq!(pixel(&nonzero, 22, 22)[3], 255);
    assert_eq!(pixel(&evenodd, 22, 22)[3], 255);
}

#[test]
fn stroke_line_and_rect() {
    let mut c = Canvas::new(40, 40).unwrap();
    c.set_stroke_css("black");
    c.set_line_width(4.0);
    c.begin_path();
    c.move_to(0.0, 20.0);
    c.line_to(40.0, 20.0);
    c.stroke();
    c.set_stroke_css("red");
    c.set_line_width(2.0);
    c.stroke_rect(5.0, 5.0, 10.0, 10.0);
    let image = img(&mut c);
    assert_eq!(pixel(&image, 20, 20), [0, 0, 0, 255]);
    assert_eq!(pixel(&image, 20, 19), [0, 0, 0, 255]);
    assert_eq!(pixel(&image, 20, 16), [0, 0, 0, 0]);
    // strokeRect edges are centered on the rectangle border.
    assert_eq!(pixel(&image, 5, 10), [255, 0, 0, 255]);
    assert_eq!(pixel(&image, 15, 10), [255, 0, 0, 255]);
    assert_eq!(pixel(&image, 10, 10), [0, 0, 0, 0]);
}

#[test]
fn line_caps_and_dash() {
    let mut c = Canvas::new(60, 30).unwrap();
    c.set_stroke_css("black");
    c.set_line_width(4.0);
    // Square caps extend 2px past endpoints.
    c.set_line_cap(LineCap::Square);
    c.begin_path();
    c.move_to(10.0, 8.0);
    c.line_to(30.0, 8.0);
    c.stroke();
    // Round join + dashed line.
    c.set_line_cap(LineCap::Butt);
    c.set_line_join(LineJoin::Bevel);
    c.set_line_dash(&[10.0, 10.0], 0.0);
    c.begin_path();
    c.move_to(0.0, 22.0);
    c.line_to(50.0, 22.0);
    c.stroke();
    let image = img(&mut c);
    assert_eq!(pixel(&image, 8, 8)[3], 255);
    assert_eq!(pixel(&image, 31, 8)[3], 255);
    assert_eq!(pixel(&image, 5, 22)[3], 255);
    assert_eq!(pixel(&image, 15, 22)[3], 0);
    assert_eq!(pixel(&image, 25, 22)[3], 255);
    assert_eq!(pixel(&image, 35, 22)[3], 0);
    assert_eq!(pixel(&image, 45, 22)[3], 255);

    // Odd dash arrays repeat to even.
    c.set_line_dash(&[10.0], 0.0);
    c.clear_rect(0.0, 0.0, 60.0, 30.0);
    c.set_line_dash(&[], 0.0);
    c.begin_path();
    c.move_to(0.0, 22.0);
    c.line_to(50.0, 22.0);
    c.stroke();
    let image = img(&mut c);
    assert_eq!(pixel(&image, 15, 22)[3], 255);
}

#[test]
fn arc_circle_and_ellipse() {
    let mut c = Canvas::new(50, 50).unwrap();
    c.set_fill_css("orange");
    c.begin_path();
    c.arc(20.0, 20.0, 12.0, 0.0, std::f32::consts::TAU, false);
    c.fill();
    // Ellipse with rotation, mostly separate.
    c.set_fill_css("cyan");
    c.begin_path();
    c.ellipse(
        38.0,
        38.0,
        8.0,
        4.0,
        std::f32::consts::FRAC_PI_4,
        0.0,
        std::f32::consts::TAU,
        false,
    );
    c.fill();
    let image = img(&mut c);
    for (x, y) in [(20, 20), (14, 20), (26, 20), (20, 14), (20, 26)] {
        assert_eq!(pixel(&image, x, y), [255, 165, 0, 255], "at {x},{y}");
    }
    assert_eq!(pixel(&image, 5, 5)[3], 0);
    assert_eq!(pixel(&image, 38, 38)[3], 255);
    assert_eq!(pixel(&image, 38, 38)[1], 255);

    // Partial arc connects from current point.
    let mut p = Canvas::new(40, 40).unwrap();
    p.set_stroke_css("black");
    p.set_line_width(3.0);
    p.begin_path();
    p.move_to(5.0, 20.0);
    p.arc(20.0, 20.0, 15.0, std::f32::consts::PI, 0.0, false);
    p.stroke();
    let image = img(&mut p);
    // Clockwise from PI to 0 sweeps through 3PI/2 (the top in y-down space).
    assert_eq!(pixel(&image, 20, 5)[3], 255);
    assert_eq!(pixel(&image, 20, 35)[3], 0);
}

#[test]
fn arc_to_rounds_corner() {
    let mut c = Canvas::new(60, 60).unwrap();
    c.set_stroke_css("black");
    c.set_line_width(3.0);
    c.begin_path();
    c.move_to(10.0, 10.0);
    c.arc_to(10.0, 50.0, 50.0, 50.0, 12.0);
    c.line_to(50.0, 50.0);
    c.stroke();
    let image = img(&mut c);
    // Straight segments.
    assert_eq!(pixel(&image, 10, 25)[3], 255);
    assert_eq!(pixel(&image, 45, 50)[3], 255);
    // The rounded corner should not pass through the sharp corner point.
    assert_eq!(pixel(&image, 9, 49)[3], 0);
    // And it should pass near the arc midpoint around (14, 45)-ish.
    let mut found_arc = false;
    for y in 36..50 {
        for x in 10..25 {
            if pixel(&image, x, y)[3] > 200 {
                found_arc = true;
            }
        }
    }
    assert!(found_arc);
}

#[test]
fn quadratic_and_bezier_curves() {
    let mut c = Canvas::new(60, 60).unwrap();
    c.set_stroke_css("black");
    c.set_line_width(2.0);
    c.begin_path();
    c.move_to(10.0, 30.0);
    c.quadratic_curve_to(30.0, 0.0, 50.0, 30.0);
    c.stroke();
    let quad_image = img(&mut c);
    // Quadratic midpoint = (30, 15).
    assert_eq!(pixel(&quad_image, 30, 15)[3], 255);
    assert_eq!(pixel(&quad_image, 30, 5)[3], 0);
    let mut b = Canvas::new(60, 60).unwrap();
    b.set_stroke_css("black");
    b.set_line_width(2.0);
    b.begin_path();
    b.move_to(5.0, 45.0);
    b.bezier_curve_to(5.0, 10.0, 45.0, 10.0, 45.0, 45.0);
    b.stroke();
    let image = img(&mut b);
    // Bezier midpoint = (25, 18.75).
    assert_eq!(pixel(&image, 25, 18)[3], 255);
    assert_eq!(pixel(&image, 25, 5)[3], 0);
}

#[test]
fn round_rect_cuts_corners() {
    let mut c = Canvas::new(60, 60).unwrap();
    c.set_fill_css("purple");
    c.begin_path();
    c.round_rect(10.0, 10.0, 40.0, 40.0, &[12.0]);
    c.fill();
    let image = img(&mut c);
    assert_eq!(pixel(&image, 30, 30), [128, 0, 128, 255]);
    assert_eq!(pixel(&image, 30, 12), [128, 0, 128, 255]);
    assert_eq!(pixel(&image, 12, 30), [128, 0, 128, 255]);
    // Corner is rounded away.
    assert_eq!(pixel(&image, 11, 11)[3], 0);
    assert_eq!(pixel(&image, 49, 49)[3], 0);
    // Four value shorthand clamps radii.
    c.reset();
    c.set_fill_css("teal");
    c.begin_path();
    c.round_rect(5.0, 5.0, 20.0, 20.0, &[4.0, 0.0, 8.0, 2.0]);
    c.fill();
    let image = img(&mut c);
    assert_eq!(pixel(&image, 5, 5)[3], 0);
    assert_eq!(pixel(&image, 15, 15)[3], 255);
}

#[test]
fn transforms_and_save_restore() {
    let mut c = Canvas::new(60, 60).unwrap();
    c.set_fill_css("red");
    c.translate(20.0, 20.0);
    c.scale(2.0, 2.0);
    c.fill_rect(0.0, 0.0, 10.0, 10.0);
    let image = img(&mut c);
    assert_eq!(pixel(&image, 25, 25), [255, 0, 0, 255]);
    assert_eq!(pixel(&image, 19, 19)[3], 0);
    assert_eq!(pixel(&image, 41, 41)[3], 0);

    let mut r = Canvas::new(60, 60).unwrap();
    r.set_fill_css("blue");
    r.translate(30.0, 0.0);
    r.rotate(std::f32::consts::FRAC_PI_2);
    r.fill_rect(0.0, 0.0, 10.0, 10.0);
    let image = img(&mut r);
    // 90 degree rotation maps (0..10, 0..10) to x 20..30, y 0..10.
    assert_eq!(pixel(&image, 25, 5), [0, 0, 255, 255]);
    assert_eq!(pixel(&image, 35, 5)[3], 0);

    let mut s = Canvas::new(40, 20).unwrap();
    s.set_fill_css("red");
    s.save();
    s.translate(10.0, 0.0);
    s.set_fill_css("blue");
    s.fill_rect(0.0, 0.0, 5.0, 20.0);
    s.restore();
    s.fill_rect(0.0, 0.0, 5.0, 20.0);
    let image = img(&mut s);
    assert_eq!(pixel(&image, 2, 10), [255, 0, 0, 255]);
    assert_eq!(pixel(&image, 12, 10), [0, 0, 255, 255]);
    assert_eq!(pixel(&image, 22, 10)[3], 0);

    // setTransform / transform / resetTransform
    let mut t = Canvas::new(40, 40).unwrap();
    t.set_fill_css("green");
    t.transform(1.0, 0.0, 0.0, 1.0, 5.0, 5.0);
    t.set_transform(1.0, 0.0, 0.0, 1.0, 10.0, 10.0);
    t.fill_rect(0.0, 0.0, 5.0, 5.0);
    t.reset_transform();
    t.fill_rect(0.0, 0.0, 5.0, 5.0);
    let image = img(&mut t);
    assert_eq!(pixel(&image, 12, 12), [0, 128, 0, 255]);
    assert_eq!(pixel(&image, 6, 6)[3], 0);
    assert_eq!(pixel(&image, 2, 2), [0, 128, 0, 255]);

    // Matrix with non-uniform skew (affine).
    let mut m = Canvas::new(40, 40).unwrap();
    m.set_fill_css("black");
    m.set_transform(1.0, 0.0, 1.0, 1.0, 0.0, 0.0); // x' = x + y
    m.fill_rect(0.0, 0.0, 10.0, 10.0);
    let image = img(&mut m);
    assert_eq!(pixel(&image, 14, 5)[3], 255);
    assert_eq!(pixel(&image, 2, 15)[3], 0);
}

#[test]
fn clip_and_nested_save_restore() {
    let mut c = Canvas::new(50, 50).unwrap();
    c.save();
    c.begin_path();
    c.rect(10.0, 10.0, 15.0, 15.0);
    c.clip();
    c.set_fill_css("blue");
    c.fill_rect(0.0, 0.0, 50.0, 50.0);
    // Nested clip intersection.
    c.save();
    c.begin_path();
    c.rect(20.0, 20.0, 20.0, 20.0);
    c.clip();
    c.set_fill_css("red");
    c.fill_rect(0.0, 0.0, 50.0, 50.0);
    c.restore();
    c.restore();
    c.fill_rect(0.0, 0.0, 5.0, 5.0);
    let image = img(&mut c);
    assert_eq!(pixel(&image, 12, 12), [0, 0, 255, 255]);
    assert_eq!(pixel(&image, 22, 22), [255, 0, 0, 255]);
    assert_eq!(pixel(&image, 15, 12), [0, 0, 255, 255]);
    assert_eq!(pixel(&image, 30, 12)[3], 0);
    assert_eq!(pixel(&image, 35, 35)[3], 0);
    assert_eq!(pixel(&image, 2, 2), [0, 0, 0, 255]);
}

#[test]
fn empty_path_clip_hides_everything() {
    let mut c = Canvas::new(10, 10).unwrap();
    c.begin_path();
    c.clip();
    c.set_fill_css("red");
    c.fill_rect(0.0, 0.0, 10.0, 10.0);
    let image = img(&mut c);
    assert_eq!(image.pixels.iter().filter(|b| **b != 0).count(), 0);
}

#[test]
fn linear_gradient_pixels_and_stop_snapshot() {
    let mut c = Canvas::new(80, 20).unwrap();
    let g = c
        .create_linear_gradient(0.0, 0.0, 80.0, 0.0)
        .unwrap();
    c.add_color_stop(g, 0.0, "#ff0000");
    c.add_color_stop(g, 1.0, "#0000ff");
    c.set_fill_style(CanvasStyle::Gradient(g));
    c.fill_rect(0.0, 0.0, 40.0, 20.0);
    let first = img(&mut c);
    let left = pixel(&first, 2, 10);
    let mid = pixel(&first, 39, 10);
    let early = pixel(&first, 20, 10);
    assert!(left[0] > 180 && left[2] < 80, "left {left:?}");
    assert!(mid[0] > 100 && mid[2] > 100, "mid {mid:?}");
    assert!(early[0] > 150 && early[2] > 40, "early {early:?}");

    // Adding a stop later must not alter already-recorded fills.
    c.add_color_stop(g, 0.75, "#00ff00");
    c.fill_rect(40.0, 0.0, 40.0, 20.0);
    let second = img(&mut c);
    assert_eq!(pixel(&second, 20, 10), early);
    assert_eq!(pixel(&second, 39, 10), mid);
    let new_green = pixel(&second, 60, 10);
    assert!(new_green[1] > 180 && new_green[0] < 80 && new_green[2] < 80, "new green {new_green:?}");
}

#[test]
fn gradient_edge_cases() {
    // No stops -> transparent.
    let mut c = Canvas::new(10, 10).unwrap();
    let g = c.create_linear_gradient(0.0, 0.0, 10.0, 0.0).unwrap();
    c.set_fill_style(CanvasStyle::Gradient(g));
    c.fill_rect(0.0, 0.0, 10.0, 10.0);
    let image = img(&mut c);
    assert_eq!(pixel(&image, 5, 5)[3], 0);

    // Degenerate coaxial gradient becomes solid last color.
    let mut d = Canvas::new(10, 10).unwrap();
    let g = d.create_linear_gradient(5.0, 5.0, 5.0, 5.0).unwrap();
    d.add_color_stop(g, 0.0, "red");
    d.add_color_stop(g, 1.0, "blue");
    d.set_fill_style(CanvasStyle::Gradient(g));
    d.fill_rect(0.0, 0.0, 10.0, 10.0);
    let image = img(&mut d);
    assert_eq!(pixel(&image, 5, 5), [0, 0, 255, 255]);

    // Invalid color stop is ignored with a diagnostic; out-of-range clamped.
    let mut e = Canvas::new(10, 10).unwrap();
    let g = e.create_linear_gradient(0.0, 0.0, 10.0, 0.0).unwrap();
    e.add_color_stop(g, -0.5, "red");
    e.add_color_stop(g, 1.5, "blue");
    e.add_color_stop(g, 0.5, "not-a-color");
    assert!(e
        .diagnostics()
        .iter()
        .any(|d| d.kind == DiagnosticKind::Clamped));
    assert!(e
        .diagnostics()
        .iter()
        .any(|d| d.kind == DiagnosticKind::InvalidArgument));
}

#[test]
fn radial_gradient_concentric_and_offset() {
    let mut c = Canvas::new(40, 40).unwrap();
    let g = c
        .create_radial_gradient(20.0, 20.0, 0.0, 20.0, 20.0, 18.0)
        .unwrap();
    c.add_color_stop(g, 0.0, "white");
    c.add_color_stop(g, 1.0, "black");
    c.set_fill_style(CanvasStyle::Gradient(g));
    c.fill_rect(0.0, 0.0, 40.0, 40.0);
    let image = img(&mut c);
    let center = pixel(&image, 20, 20);
    let edge = pixel(&image, 36, 20);
    assert!(center[0] > 230 && center[3] == 255, "center {center:?}");
    assert!(edge[0] < 40 && edge[3] == 255, "edge {edge:?}");

    // Inner radius > 0 with same center: inside hole uses first stop color.
    let mut d = Canvas::new(40, 40).unwrap();
    let g = d
        .create_radial_gradient(20.0, 20.0, 5.0, 20.0, 20.0, 15.0)
        .unwrap();
    d.add_color_stop(g, 0.0, "white");
    d.add_color_stop(g, 1.0, "black");
    d.set_fill_style(CanvasStyle::Gradient(g));
    d.fill_rect(0.0, 0.0, 40.0, 40.0);
    let image = img(&mut d);
    assert_eq!(pixel(&image, 20, 20)[0], 255);
    assert!(pixel(&image, 34, 20)[0] < 40);

    // Offset focal point r0 = 0.
    let mut e = Canvas::new(40, 40).unwrap();
    let g = e
        .create_radial_gradient(10.0, 10.0, 0.0, 20.0, 20.0, 18.0)
        .unwrap();
    e.add_color_stop(g, 0.0, "#ff0000");
    e.add_color_stop(g, 1.0, "#0000ff");
    e.set_fill_style(CanvasStyle::Gradient(g));
    e.fill_rect(0.0, 0.0, 40.0, 40.0);
    let image = img(&mut e);
    assert!(pixel(&image, 11, 11)[0] > 150);
    assert!(pixel(&image, 36, 36)[2] > 150);
}

#[test]
fn global_alpha_and_composite_modes() {
    let mut c = Canvas::new(20, 20).unwrap();
    c.set_fill_css("#ff0000");
    c.set_global_alpha(0.5);
    c.fill_rect(0.0, 0.0, 20.0, 20.0);
    let image = img(&mut c);
    let px = pixel(&image, 10, 10);
    assert_eq!(px[0], 255);
    assert!(approx(px[3], 128, 2), "{px:?}");

    // Lighter adds channels.
    let mut l = Canvas::new(10, 10).unwrap();
    l.set_fill_css("rgb(200, 0, 0)");
    l.fill_rect(0.0, 0.0, 10.0, 10.0);
    l.set_global_composite_operation("lighter");
    l.set_fill_css("rgb(0, 200, 0)");
    l.fill_rect(0.0, 0.0, 10.0, 10.0);
    let image = img(&mut l);
    assert!(is_color(pixel(&image, 5, 5), [200, 200, 0, 255], 4));

    // destination-out erases.
    let mut d = Canvas::new(20, 10).unwrap();
    d.set_fill_css("blue");
    d.fill_rect(0.0, 0.0, 20.0, 10.0);
    d.set_global_composite_operation("destination-out");
    d.fill_rect(0.0, 0.0, 10.0, 10.0);
    let image = img(&mut d);
    assert_eq!(pixel(&image, 5, 5)[3], 0);
    assert_eq!(pixel(&image, 15, 5), [0, 0, 255, 255]);

    // source-in keeps only overlap with destination.
    let mut s = Canvas::new(20, 10).unwrap();
    s.set_fill_css("blue");
    s.fill_rect(0.0, 0.0, 10.0, 10.0);
    s.set_global_composite_operation("source-in");
    s.set_fill_css("red");
    s.fill_rect(5.0, 0.0, 10.0, 10.0);
    let image = img(&mut s);
    assert_eq!(pixel(&image, 2, 5)[3], 0);
    assert_eq!(pixel(&image, 7, 5), [255, 0, 0, 255]);
    assert_eq!(pixel(&image, 12, 5)[3], 0);
}

#[test]
fn draw_image_and_source_rects() {
    let mut c = Canvas::new(40, 30).unwrap();
    let checker = checker_image();
    c.draw_image(&checker, 5.0, 5.0);
    let image = img(&mut c);
    assert_eq!(pixel(&image, 5, 5), [255, 0, 0, 255]);
    assert_eq!(pixel(&image, 6, 5), [0, 255, 0, 255]);
    assert_eq!(pixel(&image, 5, 6), [0, 0, 255, 255]);
    assert_eq!(pixel(&image, 6, 6), [255, 255, 255, 255]);
    assert_eq!(pixel(&image, 4, 4)[3], 0);

    // Scaled draw with nearest filtering.
    let mut s = Canvas::new(20, 20).unwrap();
    s.set_image_smoothing_enabled(false);
    s.draw_image_scaled(&checker, 0.0, 0.0, 10.0, 10.0);
    let image = img(&mut s);
    assert_eq!(pixel(&image, 2, 2), [255, 0, 0, 255]);
    assert_eq!(pixel(&image, 7, 2), [0, 255, 0, 255]);
    assert_eq!(pixel(&image, 2, 7), [0, 0, 255, 255]);
    assert_eq!(pixel(&image, 7, 7), [255, 255, 255, 255]);

    // Source sub-rectangle: left column (red, blue) stretched 4x8.
    let mut r = Canvas::new(20, 20).unwrap();
    r.set_image_smoothing_enabled(false);
    r.draw_image_rect(&checker, 0.0, 0.0, 1.0, 2.0, 2.0, 2.0, 4.0, 8.0);
    let image = img(&mut r);
    assert_eq!(pixel(&image, 3, 3), [255, 0, 0, 255]);
    assert_eq!(pixel(&image, 3, 8), [0, 0, 255, 255]);
    assert_eq!(pixel(&image, 7, 3)[3], 0);

    // Slightly out-of-bounds source rectangle is clipped without panicking.
    let mut o = Canvas::new(10, 10).unwrap();
    o.set_image_smoothing_enabled(false);
    o.draw_image_rect(&checker, -1.0, -1.0, 4.0, 4.0, 0.0, 0.0, 8.0, 8.0);
    let image = img(&mut o);
    assert_eq!(pixel(&image, 4, 4), [255, 255, 255, 255]);

    // Alpha image over transparent canvas.
    let semi = solid_image(4, 4, [255, 0, 0, 128]);
    let mut a = Canvas::new(4, 4).unwrap();
    a.draw_image(&semi, 0.0, 0.0);
    let image = img(&mut a);
    let px = pixel(&image, 2, 2);
    assert_eq!(px[0], 255);
    assert!(approx(px[3], 128, 2), "{px:?}");
}

#[test]
fn draw_image_bytes_png_and_failure() {
    let mut c = Canvas::new(5, 5).unwrap();
    c.draw_image_bytes(RED_PNG, 1.0, 1.0).unwrap();
    let image = img(&mut c);
    assert_eq!(pixel(&image, 1, 1), [255, 0, 0, 255]);
    assert_eq!(pixel(&image, 0, 0)[3], 0);
    let err = c.draw_image_bytes(b"not a png", 0.0, 0.0).unwrap_err();
    assert!(matches!(err, CanvasError::ImageDecode(_)));

    let mut rec = CanvasRecorder::new(5, 5).unwrap();
    let outcome = rec
        .apply(CanvasCall::DrawImageBytes {
            bytes: RED_PNG.to_vec(),
            source: None,
            dest: [2.0, 2.0, 2.0, 2.0],
        })
        .unwrap();
    assert_eq!(outcome, CanvasOutcome::None);
    let image = rec.to_scene_image().unwrap();
    assert_eq!(pixel(&image, 3, 3), [255, 0, 0, 255]);
}

#[test]
fn image_data_roundtrip_and_put_semantics() {
    let mut c = Canvas::new(8, 8).unwrap();
    let mut data = c.create_image_data(2, 2).unwrap();
    data.set_pixel(0, 0, [10, 20, 30, 255]);
    data.set_pixel(1, 0, [40, 50, 60, 255]);
    data.set_pixel(0, 1, [70, 80, 90, 255]);
    data.set_pixel(1, 1, [200, 100, 50, 255]);
    c.put_image_data(&data, 2, 2, None).unwrap();
    let got = c.get_image_data(2, 2, 2, 2).unwrap();
    assert_eq!(got.width, 2);
    assert_eq!(got.height, 2);
    assert_eq!(got.data, data.data);

    // Out-of-bounds read returns transparent pixels in requested size.
    let out = c.get_image_data(-1, -1, 5, 5).unwrap();
    assert_eq!(out.width, 5);
    assert_eq!(out.pixel(0, 0), Some([0, 0, 0, 0]));
    assert_eq!(out.pixel(2, 2), Some([0, 0, 0, 0]));
    assert_eq!(out.pixel(3, 3), Some([10, 20, 30, 255]));
    assert_eq!(out.pixel(4, 4), Some([200, 100, 50, 255]));
    assert_eq!(out.pixel(4, 2), Some([0, 0, 0, 0]));

    // putImageData ignores transform, alpha, clipping and composite.
    let mut p = Canvas::new(8, 8).unwrap();
    p.save();
    p.translate(5.0, 5.0);
    p.set_global_alpha(0.1);
    p.set_global_composite_operation("destination-out");
    p.begin_path();
    p.clip();
    p.put_image_data(&data, 0, 0, None).unwrap();
    p.restore();
    let image = img(&mut p);
    assert_eq!(pixel(&image, 0, 0), [10, 20, 30, 255]);
    assert_eq!(pixel(&image, 1, 1), [200, 100, 50, 255]);
    assert_eq!(pixel(&image, 5, 5)[3], 0);

    // Dirty rectangle updates only that region (in image-data coordinates).
    let mut cover = Canvas::new(4, 4).unwrap();
    cover.set_fill_css("blue");
    cover.fill_rect(0.0, 0.0, 4.0, 4.0);
    let mut d = CanvasImageData::new(4, 4).unwrap();
    for y in 0..4 {
        for x in 0..4 {
            d.set_pixel(x, y, [255, 0, 0, 255]);
        }
    }
    cover.put_image_data(&d, 0, 0, Some([1, 1, 2, 2])).unwrap();
    let image = img(&mut cover);
    assert_eq!(pixel(&image, 0, 0), [0, 0, 255, 255]);
    assert_eq!(pixel(&image, 2, 2), [255, 0, 0, 255]);
    assert_eq!(pixel(&image, 3, 3), [0, 0, 255, 255]);
}

#[test]
fn patterns_repeat_and_no_repeat() {
    let checker = checker_image();
    let mut c = Canvas::new(8, 8).unwrap();
    let p = c.create_pattern(&checker, Repetition::Repeat).unwrap();
    c.set_fill_style(CanvasStyle::Pattern(p));
    c.fill_rect(0.0, 0.0, 8.0, 8.0);
    let image = img(&mut c);
    for y in 0..8u32 {
        for x in 0..8u32 {
            let expected = if (x % 2, y % 2) == (0, 0) {
                [255, 0, 0, 255]
            } else if (x % 2, y % 2) == (1, 0) {
                [0, 255, 0, 255]
            } else if (x % 2, y % 2) == (0, 1) {
                [0, 0, 255, 255]
            } else {
                [255, 255, 255, 255]
            };
            assert_eq!(pixel(&image, x, y), expected, "at {x},{y}");
        }
    }

    // No-repeat paints only over the image rectangle.
    let mut n = Canvas::new(8, 8).unwrap();
    let p = n.create_pattern(&checker, Repetition::NoRepeat).unwrap();
    n.set_fill_style(CanvasStyle::Pattern(p));
    n.fill_rect(0.0, 0.0, 8.0, 8.0);
    let image = img(&mut n);
    assert_eq!(pixel(&image, 0, 0), [255, 0, 0, 255]);
    assert_eq!(pixel(&image, 1, 1), [255, 255, 255, 255]);
    assert_eq!(pixel(&image, 4, 4)[3], 0);
    assert_eq!(pixel(&image, 0, 4)[3], 0);
}

#[test]
fn shadows_offset_and_blur() {
    let mut c = Canvas::new(50, 50).unwrap();
    c.set_fill_css("#ff0000");
    c.set_shadow_css("rgba(0, 0, 0, 1)");
    c.set_shadow_offset_x(5.0);
    c.set_shadow_offset_y(5.0);
    c.fill_rect(10.0, 10.0, 15.0, 15.0);
    let image = img(&mut c);
    assert_eq!(pixel(&image, 12, 12), [255, 0, 0, 255]);
    // Offset shadow region outside the filled rect.
    let shadow = pixel(&image, 28, 28);
    assert!(shadow[0] < 20 && shadow[3] > 200, "shadow {shadow:?}");
    // Opposite corner untouched.
    assert_eq!(pixel(&image, 5, 5)[3], 0);

    // Blur spreads the shadow beyond the sharp offset rectangle.
    let mut b = Canvas::new(60, 60).unwrap();
    b.set_fill_css("#00ff00");
    b.set_shadow_css("black");
    b.set_shadow_offset_x(0.0);
    b.set_shadow_offset_y(10.0);
    b.set_shadow_blur(8.0);
    b.fill_rect(20.0, 10.0, 10.0, 10.0);
    let image = img(&mut b);
    assert_eq!(pixel(&image, 25, 15), [0, 255, 0, 255]);
    let blurred = pixel(&image, 25, 30);
    assert!(blurred[3] > 20 && blurred[3] < 240, "blurred {blurred:?}");
}

#[test]
fn text_fallback_measure_and_render() {
    let mut c = Canvas::new_with_fonts(
        120,
        80,
        kani_canvas::CanvasLimits::default(),
        FontStore::empty(),
    )
    .unwrap();
    c.set_font("20px sans-serif");
    let metrics = c.measure_text("AB");
    assert_eq!(metrics.width, 20.0);
    assert_eq!(metrics.font_bounding_box_ascent, 16.0);
    assert_eq!(metrics.font_bounding_box_descent, 4.0);
    assert_eq!(c.measure_text("A B").width, 25.0);
    assert_eq!(c.measure_text("").width, 0.0);

    c.set_fill_css("black");
    c.fill_text("AB", 10.0, 40.0);
    let image = img(&mut c);
    // Fallback tofu boxes are drawn above the baseline within the advance.
    let mut drawn = 0;
    for y in 20..40 {
        for x in 10..30 {
            if pixel(&image, x, y)[3] > 0 {
                drawn += 1;
            }
        }
    }
    assert!(drawn > 30, "fallback text drew {drawn} pixels");
    assert_eq!(pixel(&image, 10, 40)[3], 0);

    // maxWidth condenses horizontal extent.
    let mut m = Canvas::new_with_fonts(
        120,
        80,
        kani_canvas::CanvasLimits::default(),
        FontStore::empty(),
    )
    .unwrap();
    m.set_font("20px sans-serif");
    m.set_fill_css("black");
    m.fill_text_max("AB", 10.0, 40.0, 10.0);
    let image = img(&mut m);
    assert!(pixel(&image, 12, 30)[3] > 0);
    assert_eq!(pixel(&image, 25, 30)[3], 0);
    assert_eq!(m.diagnostics().len(), 0);

    // Alignment/baseline offsets.
    let mut a = Canvas::new_with_fonts(
        100,
        80,
        kani_canvas::CanvasLimits::default(),
        FontStore::empty(),
    )
    .unwrap();
    a.set_font("20px sans-serif");
    a.set_fill_css("black");
    a.set_text_align(TextAlign::Right);
    a.set_text_baseline(TextBaseline::Top);
    a.fill_text("A", 50.0, 10.0);
    let image = img(&mut a);
    // Right aligned: glyph box ends at x=50, starts around 40.
    assert_eq!(pixel(&image, 55, 20)[3], 0);
    let mut left_drawn = false;
    for x in 38..50 {
        if pixel(&image, x, 20)[3] > 0 {
            left_drawn = true;
        }
    }
    assert!(left_drawn);
    assert_eq!(pixel(&image, 44, 5)[3], 0);
}

#[test]
fn text_real_font_if_available() {
    let fonts = FontStore::new();
    if fonts.face_count() == 0 {
        eprintln!("skipping real-font test: no system fonts available");
        return;
    }
    let mut c = Canvas::new(160, 80).unwrap();
    c.set_font("40px sans-serif");
    let metrics = c.measure_text("Hello");
    assert!(metrics.width > 20.0, "width {}", metrics.width);
    assert!(metrics.font_bounding_box_ascent > 10.0);
    c.set_fill_css("black");
    c.fill_text("Hello", 10.0, 55.0);
    let image = img(&mut c);
    let mut above_baseline = 0usize;
    let mut below_baseline = 0usize;
    let mut total = 0usize;
    for y in 0..80 {
        for x in 0..160 {
            if pixel(&image, x, y)[3] > 0 {
                total += 1;
                if y < 55 {
                    above_baseline += 1;
                } else {
                    below_baseline += 1;
                }
            }
        }
    }
    assert!(total > 200, "text drew {total} pixels");
    // Latin capitals sit above the alphabetic baseline.
    assert!(
        above_baseline > below_baseline * 2,
        "above={above_baseline} below={below_baseline}"
    );

    // Stroke text also draws something.
    let mut s = Canvas::new(160, 80).unwrap();
    s.set_font("40px sans-serif");
    s.set_stroke_css("black");
    s.set_line_width(2.0);
    s.stroke_text("Hello", 10.0, 55.0);
    let image = img(&mut s);
    assert!(image.pixels.chunks_exact(4).any(|p| p[3] > 0));
}

#[test]
fn reset_clears_state_and_pixels() {
    let mut c = Canvas::new(20, 20).unwrap();
    c.set_fill_css("red");
    c.set_global_alpha(0.5);
    c.translate(5.0, 5.0);
    c.fill_rect(0.0, 0.0, 10.0, 10.0);
    let before = img(&mut c);
    assert!(before.pixels.chunks_exact(4).any(|p| p[3] > 0));
    c.reset();
    let after = img(&mut c);
    assert_eq!(after.pixels.iter().filter(|b| **b != 0).count(), 0);
    // State returns to defaults: opaque black, identity transform.
    c.fill_rect(0.0, 0.0, 5.0, 5.0);
    let image = img(&mut c);
    assert_eq!(pixel(&image, 2, 2), [0, 0, 0, 255]);
    assert_eq!(pixel(&image, 7, 7)[3], 0);
    assert!(c.display_list().len() < 5);
}

#[test]
fn determinism_and_frame_cache() {
    let build = || {
        let mut c = Canvas::new(64, 64).unwrap();
        let g = c.create_linear_gradient(0.0, 0.0, 64.0, 64.0).unwrap();
        c.add_color_stop(g, 0.0, "#123456");
        c.add_color_stop(g, 1.0, "#fedcba");
        c.set_fill_style(CanvasStyle::Gradient(g));
        c.begin_path();
        c.round_rect(4.0, 4.0, 56.0, 56.0, &[10.0]);
        c.fill();
        c.set_stroke_css("white");
        c.set_line_width(2.0);
        c.set_line_dash(&[4.0, 3.0], 1.0);
        c.begin_path();
        c.arc(32.0, 32.0, 15.0, 0.0, std::f32::consts::TAU, false);
        c.stroke();
        c.set_global_alpha(0.5);
        c.set_fill_css("yellow");
        c.begin_path();
        c.move_to(32.0, 20.0);
        c.quadratic_curve_to(50.0, 32.0, 32.0, 44.0);
        c.fill();
        c.to_scene_image().unwrap()
    };
    let a = build();
    let b = build();
    assert_eq!(a, b);

    let mut c = Canvas::new(16, 16).unwrap();
    c.set_fill_css("red");
    c.fill_rect(0.0, 0.0, 16.0, 16.0);
    let first = c.to_scene_image().unwrap();
    let stats1 = *c.stats();
    assert_eq!(stats1.frames_rasterized, 1);
    assert_eq!(stats1.cache_misses, 1);
    assert_eq!(stats1.cache_hits, 0);
    let second = c.to_scene_image().unwrap();
    assert_eq!(first, second);
    let stats2 = *c.stats();
    assert_eq!(stats2.frames_rasterized, 1);
    assert_eq!(stats2.cache_hits, 1);
    assert!(stats2.commands_recorded >= 1);
    assert!(stats2.commands_replayed >= 1);
    assert!(stats2.draw_calls >= 1);
    assert!(stats2.paths_built >= 1);
    // Dirtying re-rasterizes.
    c.fill_rect(0.0, 0.0, 4.0, 4.0);
    assert!(c.is_dirty());
    let _ = c.to_scene_image().unwrap();
    let stats3 = *c.stats();
    assert_eq!(stats3.frames_rasterized, 2);
    assert_eq!(stats3.cache_misses, 2);
}

#[test]
fn recorder_bridge_contract_and_outcomes() {
    let mut rec = CanvasRecorder::new(64, 32).unwrap();
    let calls = [
        CanvasCall::SetFillStyle {
            style: CanvasStyle::Css("#0080ff".into()),
        },
        CanvasCall::FillRect {
            x: 0.0,
            y: 0.0,
            width: 32.0,
            height: 32.0,
        },
        CanvasCall::SetFont {
            font: "16px sans-serif".into(),
        },
    ];
    for call in calls {
        assert_eq!(rec.apply(call).unwrap(), CanvasOutcome::None);
    }
    let metrics = match rec
        .apply(CanvasCall::MeasureText {
            text: "abc".into(),
        })
        .unwrap()
    {
        CanvasOutcome::TextMetrics(m) => m,
        other => panic!("unexpected outcome {other:?}"),
    };
    assert!(metrics.width > 0.0 || rec.canvas().font_store().is_empty());
    let gradient = match rec
        .apply(CanvasCall::CreateLinearGradient {
            x0: 0.0,
            y0: 0.0,
            x1: 64.0,
            y1: 0.0,
        })
        .unwrap()
    {
        CanvasOutcome::Gradient(id) => id,
        other => panic!("unexpected outcome {other:?}"),
    };
    assert_eq!(gradient, GradientId(0));
    rec.apply(CanvasCall::AddColorStop {
        gradient,
        offset: 0.0,
        color: "red".into(),
    })
    .unwrap();
    rec.apply(CanvasCall::AddColorStop {
        gradient,
        offset: 1.0,
        color: "blue".into(),
    })
    .unwrap();
    rec.apply(CanvasCall::SetFillStyle {
        style: CanvasStyle::Gradient(gradient),
    })
    .unwrap();
    rec.apply(CanvasCall::FillRect {
        x: 32.0,
        y: 0.0,
        width: 32.0,
        height: 32.0,
    })
    .unwrap();
    let image_data = match rec
        .apply(CanvasCall::CreateImageData {
            width: 2,
            height: 2,
        })
        .unwrap()
    {
        CanvasOutcome::ImageData(d) => d,
        other => panic!("unexpected outcome {other:?}"),
    };
    assert_eq!(image_data.data.len(), 16);
    let got = match rec
        .apply(CanvasCall::GetImageData {
            x: 0,
            y: 0,
            width: 2,
            height: 2,
        })
        .unwrap()
    {
        CanvasOutcome::ImageData(d) => d,
        other => panic!("unexpected outcome {other:?}"),
    };
    assert_eq!(got.pixel(0, 0), Some([0, 128, 255, 255]));
    let image = rec.to_scene_image().unwrap();
    assert_eq!(pixel(&image, 10, 10), [0, 128, 255, 255]);
    assert!(pixel(&image, 60, 10)[2] > 180);
    assert!(!rec.display_list().is_empty());
    assert!(rec.stats().commands_recorded > 0);
    // Pattern outcome.
    let pattern_id = match rec
        .apply(CanvasCall::CreatePattern {
            image: Arc::new(solid_image(1, 1, [1, 2, 3, 255])),
            repetition: Repetition::Repeat,
        })
        .unwrap()
    {
        CanvasOutcome::Pattern(id) => id,
        other => panic!("unexpected outcome {other:?}"),
    };
    assert_eq!(pattern_id.0, 0);
}

#[test]
fn malformed_and_edge_cases_are_tolerated() {
    let mut c = Canvas::new(20, 20).unwrap();
    c.set_global_alpha(f32::NAN);
    c.scale(f32::INFINITY, 1.0);
    c.translate(f32::NAN, 0.0);
    c.rotate(f32::NAN);
    c.transform(f32::NAN, 0.0, 0.0, 1.0, 0.0, 0.0);
    c.set_line_width(0.0);
    c.set_line_width(-2.0);
    c.set_miter_limit(0.0);
    c.set_line_dash(&[1.0, -1.0], 0.0);
    c.set_fill_css("definitely-not-a-color");
    c.set_shadow_blur(-1.0);
    c.set_shadow_css("???");
    c.set_shadow_offset_x(f32::NAN);
    c.set_font("not a font");
    c.set_global_composite_operation("bogus-mode");
    c.restore(); // underflow
    c.begin_path();
    c.move_to(f32::NAN, 1.0);
    c.line_to(1.0, f32::NAN);
    c.arc(5.0, 5.0, -1.0, 0.0, 1.0, false);
    c.arc_to(1.0, 1.0, 5.0, 5.0, -1.0);
    c.rect(f32::NAN, 0.0, 1.0, 1.0);
    c.round_rect(0.0, 0.0, 10.0, 10.0, &[]);
    c.round_rect(0.0, 0.0, 10.0, 10.0, &[-1.0]);
    c.fill_rect(f32::NAN, 0.0, 5.0, 5.0);
    c.fill_rect(0.0, 0.0, 0.0, 5.0);
    c.stroke_rect(f32::INFINITY, 0.0, 5.0, 5.0);
    c.clear_rect(f32::NAN, 0.0, 5.0, 5.0);
    c.fill_text("x", f32::NAN, 0.0);
    c.fill_text("", 0.0, 0.0);
    c.fill_text_max("x", 0.0, 0.0, f32::NAN);
    c.stroke_text("x", f32::NAN, 0.0);
    c.add_color_stop(GradientId(99), 0.5, "red");
    assert!(matches!(
        c.create_radial_gradient(0.0, 0.0, -1.0, 1.0, 1.0, 1.0),
        Err(CanvasError::InvalidArgument(_))
    ));
    assert!(matches!(
        c.create_linear_gradient(f32::NAN, 0.0, 1.0, 1.0),
        Err(CanvasError::InvalidArgument(_))
    ));
    assert!(matches!(
        c.create_image_data(0, 10),
        Err(CanvasError::TooLarge { .. })
    ));
    assert!(matches!(
        c.get_image_data(0, 0, 0, 1),
        Err(CanvasError::InvalidArgument(_))
    ));
    let bad = CanvasImageData {
        width: 2,
        height: 2,
        data: vec![0; 3],
    };
    assert!(matches!(
        c.put_image_data(&bad, 0, 0, None),
        Err(CanvasError::InvalidImageData(_))
    ));
    assert!(matches!(
        c.apply(CanvasCall::DrawImage {
            image: Arc::new(solid_image(1, 1, [255, 0, 0, 255])),
            source: Some([0.0, 0.0, -1.0, 1.0]),
            dest: [0.0, 0.0, 10.0, 10.0],
        }),
        Ok(CanvasOutcome::None)
    ));
    assert!(matches!(
        c.apply(CanvasCall::SetFillStyle {
            style: CanvasStyle::Gradient(GradientId(123)),
        }),
        Ok(CanvasOutcome::None)
    ));
    // No panic, diagnostics were collected, and state stayed usable.
    assert!(!c.diagnostics().is_empty());
    assert!(c
        .diagnostics()
        .iter()
        .any(|d| d.kind == DiagnosticKind::InvalidArgument));
    assert!(c
        .diagnostics()
        .iter()
        .any(|d| d.kind == DiagnosticKind::Unsupported));
    assert!(c
        .diagnostics()
        .iter()
        .any(|d| d.kind == DiagnosticKind::Resource));
    c.set_global_alpha(1.0);
    c.set_fill_css("red");
    c.fill_rect(0.0, 0.0, 10.0, 10.0);
    let image = img(&mut c);
    assert_eq!(pixel(&image, 5, 5), [255, 0, 0, 255]);
    // Unknown gradient id did not replace the previous fill style.
    assert_eq!(pixel(&image, 5, 5)[3], 255);
}

#[test]
fn large_canvas_guard_and_image_validation() {
    assert!(matches!(
        Canvas::new(100_000, 10),
        Err(CanvasError::TooLarge { .. })
    ));
    assert!(matches!(
        Canvas::new(9000, 9000),
        Err(CanvasError::TooLarge { .. })
    ));
    assert!(matches!(
        Canvas::new(0, 10),
        Err(CanvasError::TooLarge { .. })
    ));
    let limits = kani_canvas::CanvasLimits {
        max_dimension: 64,
        max_pixels: 4096,
    };
    assert!(Canvas::new_with_limits(64, 64, limits).is_ok());
    assert!(matches!(
        Canvas::new_with_limits(65, 10, limits),
        Err(CanvasError::TooLarge { .. })
    ));
    assert!(matches!(
        Canvas::new_with_limits(64, 65, limits),
        Err(CanvasError::TooLarge { .. })
    ));
    let tiny_pixels = kani_canvas::CanvasLimits {
        max_dimension: 64,
        max_pixels: 100,
    };
    assert!(matches!(
        Canvas::new_with_limits(20, 20, tiny_pixels),
        Err(CanvasError::TooLarge { .. })
    ));
    let mut c = Canvas::new_with_limits(16, 16, limits).unwrap();
    assert!(matches!(
        c.resize(65, 16),
        Err(CanvasError::TooLarge { .. })
    ));
    assert_eq!(c.width(), 16);
    assert_eq!(c.height(), 16);
    assert!(c.resize(32, 32).is_ok());

    assert!(matches!(
        CanvasImage::new(100_000, 1),
        Err(CanvasError::TooLarge { .. })
    ));
    assert!(matches!(
        CanvasImage::from_rgba8(2, 2, vec![0; 15]),
        Err(CanvasError::InvalidImageData(_))
    ));
}

#[test]
fn query_calls_do_not_dirty_frame() {
    let mut c = Canvas::new(20, 20).unwrap();
    c.set_fill_css("red");
    c.fill_rect(0.0, 0.0, 20.0, 20.0);
    let _ = c.to_scene_image().unwrap();
    let stats_before = *c.stats();
    // Style changes without drawing keep the cached frame clean.
    c.set_fill_css("blue");
    c.set_global_alpha(0.5);
    c.measure_text("abc");
    let _ = c.measure_text("def");
    c.to_scene_image().unwrap();
    let stats_after = *c.stats();
    assert_eq!(stats_after.frames_rasterized, stats_before.frames_rasterized);
    assert_eq!(stats_after.cache_hits, stats_before.cache_hits + 1);
}

#[test]
fn arc_anticlockwise_and_full_circle() {
    // Full circle.
    let mut c = Canvas::new(40, 40).unwrap();
    c.set_fill_css("red");
    c.begin_path();
    c.arc(20.0, 20.0, 15.0, 0.0, 0.0, false);
    c.fill();
    let image = img(&mut c);
    assert_eq!(pixel(&image, 20, 20)[3], 0);

    let mut full = Canvas::new(40, 40).unwrap();
    full.set_fill_css("red");
    full.begin_path();
    full.arc(
        20.0,
        20.0,
        15.0,
        0.0,
        std::f32::consts::TAU,
        false,
    );
    full.fill();
    let image = img(&mut full);
    assert_eq!(pixel(&image, 20, 20), [255, 0, 0, 255]);
    assert_eq!(pixel(&image, 20, 8), [255, 0, 0, 255]);
    assert_eq!(pixel(&image, 20, 3)[3], 0); // outside the radius-15 circle

    // Anticlockwise PI..0 sweeps through PI/2 (bottom in y-down space).
    let mut a = Canvas::new(40, 40).unwrap();
    a.set_stroke_css("black");
    a.set_line_width(3.0);
    a.begin_path();
    a.move_to(5.0, 20.0);
    a.arc(20.0, 20.0, 15.0, std::f32::consts::PI, 0.0, true);
    a.stroke();
    let image = img(&mut a);
    assert_eq!(pixel(&image, 20, 35)[3], 255);
    assert_eq!(pixel(&image, 20, 5)[3], 0);
}

#[test]
fn pattern_repeat_x_clips_y() {
    let checker = checker_image();
    let mut c = Canvas::new(10, 10).unwrap();
    let p = c.create_pattern(&checker, Repetition::RepeatX).unwrap();
    c.set_fill_style(CanvasStyle::Pattern(p));
    c.fill_rect(0.0, 0.0, 10.0, 10.0);
    let image = img(&mut c);
    assert_eq!(pixel(&image, 0, 0), [255, 0, 0, 255]);
    assert_eq!(pixel(&image, 0, 1), [0, 0, 255, 255]);
    // Repetition along x.
    assert_eq!(pixel(&image, 4, 0), [255, 0, 0, 255]);
    assert_eq!(pixel(&image, 5, 0), [0, 255, 0, 255]);
    // No repetition along y: rows below the image height stay transparent.
    assert_eq!(pixel(&image, 0, 5)[3], 0);
}

#[test]
fn font_shorthand_parsing() {
    let f = CanvasFont::parse("italic bold 16px 'DejaVu Sans', sans-serif").unwrap();
    assert_eq!(f.family, "DejaVu Sans");
    assert_eq!(f.size, 16.0);
    assert_eq!(f.weight, 700);
    assert!(f.italic);
    let f = CanvasFont::parse("600 12pt/1.5 monospace").unwrap();
    assert_eq!(f.family, "monospace");
    assert_eq!(f.weight, 600);
    assert!(!f.italic);
    assert!((f.size - 16.0).abs() < 0.01);
    assert!(CanvasFont::parse("no size here").is_err());
}

#[test]
fn recorder_covers_all_bridge_calls() {
    let mut rec = CanvasRecorder::new(80, 60).unwrap();
    let gradient = match rec
        .apply(CanvasCall::CreateLinearGradient {
            x0: 0.0,
            y0: 0.0,
            x1: 80.0,
            y1: 0.0,
        })
        .unwrap()
    {
        CanvasOutcome::Gradient(id) => id,
        _ => panic!("gradient expected"),
    };
    rec.apply(CanvasCall::AddColorStop {
        gradient,
        offset: 0.0,
        color: "red".into(),
    })
    .unwrap();
    rec.apply(CanvasCall::AddColorStop {
        gradient,
        offset: 1.0,
        color: "blue".into(),
    })
    .unwrap();
    let pattern = match rec
        .apply(CanvasCall::CreatePattern {
            image: Arc::new(solid_image(2, 2, [0, 255, 0, 255])),
            repetition: Repetition::Repeat,
        })
        .unwrap()
    {
        CanvasOutcome::Pattern(id) => id,
        _ => panic!("pattern expected"),
    };
    let calls = vec![
        CanvasCall::Save,
        CanvasCall::Scale { x: 1.0, y: 1.0 },
        CanvasCall::Rotate { angle: 0.0 },
        CanvasCall::Translate { x: 0.0, y: 0.0 },
        CanvasCall::Transform {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            e: 0.0,
            f: 0.0,
        },
        CanvasCall::SetTransform {
            a: 1.0,
            b: 0.0,
            c: 0.0,
            d: 1.0,
            e: 0.0,
            f: 0.0,
        },
        CanvasCall::ResetTransform,
        CanvasCall::SetGlobalAlpha { alpha: 0.9 },
        CanvasCall::SetGlobalCompositeOperation {
            operation: "source-over".into(),
        },
        CanvasCall::SetLineWidth { width: 2.0 },
        CanvasCall::SetLineCap {
            cap: LineCap::Round,
        },
        CanvasCall::SetLineJoin {
            join: LineJoin::Round,
        },
        CanvasCall::SetMiterLimit { limit: 4.0 },
        CanvasCall::SetLineDash {
            segments: vec![3.0, 2.0],
            offset: 1.0,
        },
        CanvasCall::SetFillStyle {
            style: CanvasStyle::Gradient(gradient),
        },
        CanvasCall::SetStrokeStyle {
            style: CanvasStyle::Color(kani_canvas::Color::BLACK),
        },
        CanvasCall::SetShadowBlur { blur: 0.0 },
        CanvasCall::SetShadowColor {
            color: "transparent".into(),
        },
        CanvasCall::SetShadowOffsetX { offset: 0.0 },
        CanvasCall::SetShadowOffsetY { offset: 0.0 },
        CanvasCall::SetFont {
            font: "12px sans-serif".into(),
        },
        CanvasCall::SetTextAlign {
            align: TextAlign::Left,
        },
        CanvasCall::SetTextBaseline {
            baseline: TextBaseline::Alphabetic,
        },
        CanvasCall::SetDirection {
            direction: TextDirection::Ltr,
        },
        CanvasCall::SetImageSmoothingEnabled { enabled: false },
        CanvasCall::BeginPath,
        CanvasCall::MoveTo { x: 4.0, y: 4.0 },
        CanvasCall::LineTo { x: 40.0, y: 4.0 },
        CanvasCall::QuadraticCurveTo {
            cpx: 50.0,
            cpy: 10.0,
            x: 60.0,
            y: 4.0,
        },
        CanvasCall::BezierCurveTo {
            cp1x: 10.0,
            cp1y: 20.0,
            cp2x: 20.0,
            cp2y: 20.0,
            x: 30.0,
            y: 20.0,
        },
        CanvasCall::Arc {
            x: 30.0,
            y: 30.0,
            radius: 8.0,
            start_angle: 0.0,
            end_angle: 2.0,
            anticlockwise: false,
        },
        CanvasCall::ArcTo {
            x1: 20.0,
            y1: 40.0,
            x2: 40.0,
            y2: 40.0,
            radius: 5.0,
        },
        CanvasCall::Ellipse {
            x: 50.0,
            y: 40.0,
            radius_x: 8.0,
            radius_y: 4.0,
            rotation: 0.2,
            start_angle: 0.0,
            end_angle: 3.0,
            anticlockwise: false,
        },
        CanvasCall::Rect {
            x: 4.0,
            y: 48.0,
            width: 20.0,
            height: 8.0,
        },
        CanvasCall::RoundRect {
            x: 28.0,
            y: 48.0,
            width: 20.0,
            height: 8.0,
            radii: vec![2.0],
        },
        CanvasCall::ClosePath,
        CanvasCall::Fill {
            rule: FillRule::EvenOdd,
        },
        CanvasCall::Stroke,
        CanvasCall::Clip {
            rule: FillRule::NonZero,
        },
        CanvasCall::FillRect {
            x: 2.0,
            y: 2.0,
            width: 10.0,
            height: 6.0,
        },
        CanvasCall::StrokeRect {
            x: 2.0,
            y: 10.0,
            width: 10.0,
            height: 6.0,
        },
        CanvasCall::ClearRect {
            x: 0.0,
            y: 0.0,
            width: 1.0,
            height: 1.0,
        },
        CanvasCall::FillText {
            text: "Hi".into(),
            x: 5.0,
            y: 50.0,
            max_width: None,
        },
        CanvasCall::StrokeText {
            text: "Hi".into(),
            x: 5.0,
            y: 55.0,
            max_width: Some(20.0),
        },
        CanvasCall::SetFillStyle {
            style: CanvasStyle::Pattern(pattern),
        },
        CanvasCall::SetGlobalAlpha { alpha: 0.5 },
        CanvasCall::FillRect {
            x: 10.0,
            y: 10.0,
            width: 8.0,
            height: 8.0,
        },
        CanvasCall::Restore,
    ];
    for call in calls {
        rec.apply(call).unwrap();
    }
    let image = rec.to_scene_image().unwrap();
    assert_eq!(image.width, 80);
    assert_eq!(image.height, 60);
    assert!(image.pixels.chunks_exact(4).any(|p| p[3] > 0));
    assert!(rec.stats().draw_calls > 0);
    assert!(rec.stats().commands_recorded > 20);
    // Reset is accepted and clears the display list.
    rec.apply(CanvasCall::Reset).unwrap();
    assert!(rec.display_list().is_empty());
    let cleared = rec.to_scene_image().unwrap();
    assert_eq!(cleared.pixels.iter().filter(|b| **b != 0).count(), 0);
}

#[test]
fn partial_clear_rect_erases_only_the_region() {
    let mut c = Canvas::new(24, 24).unwrap();
    c.set_fill_css("#ff0000");
    c.fill_rect(0.0, 0.0, 24.0, 24.0);
    c.set_fill_css("#0000ff");
    c.fill_rect(8.0, 0.0, 16.0, 24.0);
    c.clear_rect(6.0, 6.0, 12.0, 12.0);
    let image = img(&mut c);
    // Left red region survives, blue region survives outside the hole.
    assert!(is_color(pixel(&image, 2, 12), [255, 0, 0, 255], 2));
    assert!(is_color(pixel(&image, 20, 12), [0, 0, 255, 255], 2));
    // The middle is truly transparent even though it crossed both draws.
    assert_eq!(pixel(&image, 10, 10)[3], 0);
    assert_eq!(pixel(&image, 16, 16)[3], 0);
    // clearRect respects the current clip and transform.
    c.save();
    c.begin_path();
    c.rect(0.0, 0.0, 4.0, 24.0);
    c.clip();
    c.clear_rect(0.0, 0.0, 10.0, 24.0);
    c.restore();
    let image = img(&mut c);
    assert_eq!(pixel(&image, 2, 2)[3], 0);
    assert!(is_color(pixel(&image, 20, 2), [0, 0, 255, 255], 2));
}

#[test]
fn composite_modes_match_porter_duff_pixels() {
    // multiply / screen
    let mut c = Canvas::new(10, 10).unwrap();
    c.set_fill_css("#ff0000");
    c.fill_rect(0.0, 0.0, 10.0, 10.0);
    c.set_global_composite_operation("multiply");
    c.set_fill_css("#00ff00");
    c.fill_rect(0.0, 0.0, 10.0, 10.0);
    assert!(is_color(pixel(&img(&mut c), 5, 5), [0, 0, 0, 255], 3));

    let mut c = Canvas::new(10, 10).unwrap();
    c.set_fill_css("#ff0000");
    c.fill_rect(0.0, 0.0, 10.0, 10.0);
    c.set_global_composite_operation("screen");
    c.set_fill_css("#00ff00");
    c.fill_rect(0.0, 0.0, 10.0, 10.0);
    assert!(is_color(pixel(&img(&mut c), 5, 5), [255, 255, 0, 255], 3));

    // destination-over leaves overlapping destination, fills transparent area.
    let mut c = Canvas::new(20, 10).unwrap();
    c.set_fill_css("#ff0000");
    c.fill_rect(0.0, 0.0, 10.0, 10.0);
    c.set_global_composite_operation("destination-over");
    c.set_fill_css("#0000ff");
    c.fill_rect(5.0, 0.0, 15.0, 10.0);
    let image = img(&mut c);
    assert!(is_color(pixel(&image, 2, 5), [255, 0, 0, 255], 2));
    assert!(is_color(pixel(&image, 7, 5), [255, 0, 0, 255], 2));
    assert!(is_color(pixel(&image, 15, 5), [0, 0, 255, 255], 2));

    // xor clears the overlap.
    let mut c = Canvas::new(20, 10).unwrap();
    c.set_fill_css("#ff0000");
    c.fill_rect(0.0, 0.0, 10.0, 10.0);
    c.set_global_composite_operation("xor");
    c.set_fill_css("#0000ff");
    c.fill_rect(5.0, 0.0, 15.0, 10.0);
    let image = img(&mut c);
    assert!(is_color(pixel(&image, 2, 5), [255, 0, 0, 255], 2));
    assert_eq!(pixel(&image, 7, 5)[3], 0);
    assert!(is_color(pixel(&image, 15, 5), [0, 0, 255, 255], 2));

    // source-out keeps source only where destination was transparent.
    let mut c = Canvas::new(20, 10).unwrap();
    c.set_fill_css("#ff0000");
    c.fill_rect(0.0, 0.0, 10.0, 10.0);
    c.set_global_composite_operation("source-out");
    c.set_fill_css("#0000ff");
    c.fill_rect(5.0, 0.0, 15.0, 10.0);
    let image = img(&mut c);
    assert_eq!(pixel(&image, 2, 5)[3], 0);
    assert_eq!(pixel(&image, 7, 5)[3], 0);
    assert!(is_color(pixel(&image, 15, 5), [0, 0, 255, 255], 2));

    // destination-atop keeps destination under source and source outside it.
    let mut c = Canvas::new(20, 10).unwrap();
    c.set_fill_css("#ff0000");
    c.fill_rect(0.0, 0.0, 10.0, 10.0);
    c.set_global_composite_operation("destination-atop");
    c.set_fill_css("#0000ff");
    c.fill_rect(5.0, 0.0, 15.0, 10.0);
    let image = img(&mut c);
    assert_eq!(pixel(&image, 2, 5)[3], 0);
    assert!(is_color(pixel(&image, 7, 5), [255, 0, 0, 255], 2));
    assert!(is_color(pixel(&image, 15, 5), [0, 0, 255, 255], 2));
}

#[test]
fn gradient_and_pattern_text_and_antialiased_edges() {
    // Anti-aliased diagonal edge has intermediate alpha values.
    let mut c = Canvas::new(20, 20).unwrap();
    c.set_fill_css("#ff0000");
    c.begin_path();
    c.move_to(0.0, 0.0);
    c.line_to(20.0, 0.0);
    c.line_to(0.0, 20.0);
    c.close_path();
    c.fill();
    let image = img(&mut c);
    assert!(image
        .pixels
        .chunks_exact(4)
        .any(|p| p[3] > 0 && p[3] < 255));

    // Gradient fillText.
    let mut c = Canvas::new_with_fonts(80, 30, kani_canvas::CanvasLimits::default(), FontStore::empty()).unwrap();
    c.set_font("bold 24px sans-serif");
    let g = c.create_linear_gradient(0.0, 0.0, 26.0, 0.0).unwrap();
    c.add_color_stop(g, 0.0, "#ff0000");
    c.add_color_stop(g, 1.0, "#0000ff");
    c.set_fill_style(CanvasStyle::Gradient(g));
    c.fill_text("AB", 2.0, 24.0);
    let image = img(&mut c);
    let reds = image
        .pixels
        .chunks_exact(4)
        .filter(|p| p[0] > 150 && p[2] < 100 && p[3] > 0)
        .count();
    let blues = image
        .pixels
        .chunks_exact(4)
        .filter(|p| p[2] > 150 && p[0] < 100 && p[3] > 0)
        .count();
    assert!(reds > 0 && blues > 0, "reds={reds} blues={blues}");

    // Pattern fill for text and stroke.
    let checker = checker_image();
    let pattern = c.create_pattern(&checker, Repetition::Repeat).unwrap();
    c.set_fill_style(CanvasStyle::Pattern(pattern));
    c.fill_text("AB", 2.0, 24.0);
    let image = img(&mut c);
    let colored = image
        .pixels
        .chunks_exact(4)
        .filter(|p| p[3] > 0 && (p[0] != p[1] || p[1] != p[2]))
        .count();
    assert!(colored > 0, "pattern text should be colored");

    let mut c = Canvas::new(40, 20).unwrap();
    let checker = checker_image();
    let pattern = c.create_pattern(&checker, Repetition::Repeat).unwrap();
    c.set_stroke_style(CanvasStyle::Pattern(pattern));
    c.set_line_width(6.0);
    c.begin_path();
    c.move_to(2.0, 10.0);
    c.line_to(38.0, 10.0);
    c.stroke();
    let image = img(&mut c);
    assert!(image.pixels.chunks_exact(4).any(|p| p[0] > 200 && p[3] > 200));
    assert!(image.pixels.chunks_exact(4).any(|p| p[2] > 200 && p[3] > 200));
}
