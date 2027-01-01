use kani_render::{
    decode_svg_bytes_with_diagnostics, decode_svg_bytes_with_size, parse_rich_text,
    FontStore, GlyphAtlas, GlyphBitmap, GlyphCacheKey, TextFormat, TextStyle,
    ImageDecodeLimits, decode_svg_bytes_with_limits,
};

fn svg_pixel(data: &kani_render::ImageData, x: u32, y: u32) -> [u8; 4] {
    data.pixel(x, y).unwrap_or([0, 0, 0, 0])
}

fn decode_svg(svg: &str, w: u32, h: u32) -> kani_render::ImageData {
    decode_svg_bytes_with_size(svg.as_bytes(), w, h)
        .unwrap_or_else(|e| panic!("svg decode failed: {e}"))
}

#[test]
fn svg_viewbox_preserve_aspect_ratio_and_transforms() {
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="20" height="10" viewBox="0 0 10 10" preserveAspectRatio="xMidYMid meet">
        <rect width="10" height="10" fill="#ff0000"/>
    </svg>"##;
    let img = decode_svg(svg, 20, 10);
    assert_eq!(img.width, 20);
    assert_eq!(img.height, 10);
    assert_eq!(svg_pixel(&img, 2, 5)[3], 0, "letterboxed left region");
    assert_eq!(svg_pixel(&img, 7, 5), [255, 0, 0, 255]);

    let none = r##"<svg width="20" height="10" viewBox="0 0 10 10" preserveAspectRatio="none">
        <rect width="10" height="10" fill="#00ff00"/>
    </svg>"##;
    let img = decode_svg(none, 20, 10);
    assert_eq!(svg_pixel(&img, 1, 1), [0, 255, 0, 255]);
    assert_eq!(svg_pixel(&img, 18, 8), [0, 255, 0, 255]);

    let transformed = r##"<svg width="20" height="10" viewBox="0 0 20 10">
        <g transform="translate(10,0)">
            <rect width="10" height="10" fill="#0000ff" transform="scale(0.5)"/>
        </g>
    </svg>"##;
    let img = decode_svg(transformed, 20, 10);
    assert_eq!(svg_pixel(&img, 2, 5)[3], 0);
    assert_eq!(svg_pixel(&img, 13, 2), [0, 0, 255, 255]);
    assert_eq!(svg_pixel(&img, 18, 8)[3], 0);

    let rotated = r##"<svg width="10" height="10" viewBox="0 0 10 10">
        <rect x="-1" y="0" width="12" height="2" fill="#00ffff" transform="rotate(90 5 5)"/>
    </svg>"##;
    let img = decode_svg(rotated, 10, 10);
    // A horizontal bar rotated clockwise around (5,5) becomes vertical.
    assert!(img.rgba.chunks_exact(4).any(|p| p == [0, 255, 255, 255]));
}

#[test]
fn svg_linear_radial_gradients_and_stroke_gradient() {
    let linear = r##"<svg width="20" height="10" viewBox="0 0 20 10">
        <defs>
            <linearGradient id="g" x1="0" y1="0" x2="1" y2="0">
                <stop offset="0" stop-color="#ff0000"/>
                <stop offset="1" stop-color="#0000ff"/>
            </linearGradient>
        </defs>
        <rect width="20" height="10" fill="url(#g)"/>
    </svg>"##;
    let img = decode_svg(linear, 20, 10);
    let left = svg_pixel(&img, 1, 5);
    let right = svg_pixel(&img, 18, 5);
    assert!(left[0] > 220 && left[2] < 40, "left={left:?}");
    assert!(right[2] > 220 && right[0] < 40, "right={right:?}");
    let mid = svg_pixel(&img, 10, 5);
    assert!(mid[0] > 60 && mid[0] < 210 && mid[2] > 60 && mid[2] < 210, "mid={mid:?}");

    let radial = r##"<svg width="20" height="20" viewBox="0 0 20 20">
        <defs>
            <radialGradient id="r" cx="50%" cy="50%" r="50%">
                <stop offset="0" stop-color="#ff0000"/>
                <stop offset="1" stop-color="#0000ff"/>
            </radialGradient>
        </defs>
        <rect width="20" height="20" fill="url(#r)"/>
    </svg>"##;
    let img = decode_svg(radial, 20, 20);
    let center = svg_pixel(&img, 10, 10);
    let corner = svg_pixel(&img, 1, 1);
    assert!(center[0] > 200 && center[2] < 80, "center={center:?}");
    assert!(corner[2] > 180 && corner[0] < 80, "corner={corner:?}");

    let stroke = r##"<svg width="20" height="10" viewBox="0 0 20 10">
        <defs>
            <linearGradient id="gs" x1="0" y1="0" x2="1" y2="0">
                <stop offset="0" stop-color="#ff0000"/>
                <stop offset="1" stop-color="#00ff00"/>
            </linearGradient>
        </defs>
        <path d="M 0 5 L 20 5" stroke="url(#gs)" stroke-width="4" fill="none"/>
    </svg>"##;
    let img = decode_svg(stroke, 20, 10);
    let l = svg_pixel(&img, 1, 5);
    let r = svg_pixel(&img, 18, 5);
    assert!(l[0] > 180 && l[1] < 100, "l={l:?}");
    assert!(r[1] > 180 && r[0] < 100, "r={r:?}");
}

#[test]
fn svg_css_selectors_style_attribute_clip_text_and_use() {
    let css = r##"<svg width="30" height="10" viewBox="0 0 30 10">
        <style>
            rect { fill: #ff0000; }
            .green { fill: #00ff00; }
            #blue { fill: #0000ff; }
        </style>
        <rect x="0" width="10" height="10"/>
        <rect x="10" width="10" height="10" class="green" style="fill:#ffff00"/>
        <rect x="20" width="10" height="10" id="blue"/>
    </svg>"##;
    let img = decode_svg(css, 30, 10);
    assert_eq!(svg_pixel(&img, 5, 5), [255, 0, 0, 255]);
    assert_eq!(svg_pixel(&img, 15, 5), [255, 255, 0, 255]);
    assert_eq!(svg_pixel(&img, 25, 5), [0, 0, 255, 255]);

    let clip = r##"<svg width="20" height="20" viewBox="0 0 20 20">
        <defs><clipPath id="c"><rect x="5" y="5" width="10" height="10"/></clipPath></defs>
        <rect width="20" height="20" fill="#ff0000" clip-path="url(#c)"/>
    </svg>"##;
    let img = decode_svg(clip, 20, 20);
    assert_eq!(svg_pixel(&img, 10, 10), [255, 0, 0, 255]);
    assert_eq!(svg_pixel(&img, 2, 2)[3], 0);
    assert_eq!(svg_pixel(&img, 18, 18)[3], 0);

    let use_svg = r##"<svg width="20" height="20" viewBox="0 0 20 20">
        <defs>
            <rect id="tile" width="8" height="8" fill="#00ff00"/>
            <symbol id="sym" viewBox="0 0 10 10"><circle cx="5" cy="5" r="5" fill="#0000ff"/></symbol>
        </defs>
        <use href="#tile" x="2" y="2"/>
        <use href="#sym" x="10" y="10" width="10" height="10"/>
    </svg>"##;
    let img = decode_svg(use_svg, 20, 20);
    assert_eq!(svg_pixel(&img, 5, 5), [0, 255, 0, 255]);
    assert_eq!(svg_pixel(&img, 15, 15), [0, 0, 255, 255]);

    let nested = r##"<svg width="20" height="20" viewBox="0 0 20 20">
        <svg x="5" y="5" width="10" height="10" viewBox="0 0 10 10">
            <rect width="10" height="10" fill="#ff00ff"/>
        </svg>
    </svg>"##;
    let img = decode_svg(nested, 20, 20);
    assert_eq!(svg_pixel(&img, 10, 10), [255, 0, 255, 255]);
    assert_eq!(svg_pixel(&img, 2, 2)[3], 0);

    let mask = r##"<svg width="20" height="20" viewBox="0 0 20 20">
        <defs><mask id="m"><rect x="4" y="4" width="12" height="12" fill="#ffffff"/></mask></defs>
        <rect width="20" height="20" fill="#ff8800" mask="url(#m)"/>
    </svg>"##;
    let img = decode_svg(mask, 20, 20);
    assert_eq!(svg_pixel(&img, 10, 10), [255, 136, 0, 255]);
    assert_eq!(svg_pixel(&img, 1, 1)[3], 0);

    let text = r##"<svg width="40" height="24" viewBox="0 0 40 24">
        <text x="20" y="18" font-size="18" fill="#ff0000" text-anchor="middle">Hi</text>
    </svg>"##;
    let img = decode_svg(text, 40, 24);
    let red_pixels = img
        .rgba
        .chunks_exact(4)
        .filter(|px| px[0] > 200 && px[1] < 50 && px[2] < 50 && px[3] > 32)
        .count();
    assert!(red_pixels > 10, "expected rendered red text pixels, got {red_pixels}");
}

#[test]
fn svg_filter_blur_offset_flood_chain() {
    // Gaussian blur spreads a white bar; offset then moves it.
    let svg = r##"<svg width="20" height="20" viewBox="0 0 20 20">
        <defs><filter id="f" x="-50%" y="-50%" width="200%" height="200%">
            <feGaussianBlur stdDeviation="2"/>
        </filter></defs>
        <rect x="9" y="0" width="2" height="20" fill="#ffffff" filter="url(#f)"/>
    </svg>"##;
    let (_img, diags) = decode_svg_bytes_with_diagnostics(svg.as_bytes(), Some(20), Some(20)).unwrap();
    assert!(!diags.iter().any(|d| d.contains("filter")), "{diags:?}");
    let img = decode_svg(svg, 20, 20);
    let center = svg_pixel(&img, 10, 10);
    assert!(center[3] > 20, "blurred center should have alpha, {center:?}");
    assert!(center[0] > 100, "blurred center should be bright, {center:?}");
    let far = svg_pixel(&img, 0, 10);
    assert!(far[3] < center[3], "far pixel dimmer than center {far:?} vs {center:?}");

    let off = r##"<svg width="20" height="20" viewBox="0 0 20 20">
        <defs><filter id="f" filterUnits="userSpaceOnUse" x="0" y="0" width="20" height="20">
            <feOffset dx="5" dy="3"/>
        </filter></defs>
        <rect x="2" y="2" width="4" height="4" fill="#ff0000" filter="url(#f)"/>
    </svg>"##;
    let img = decode_svg(off, 20, 20);
    assert_eq!(svg_pixel(&img, 8, 6), [255, 0, 0, 255]);
    assert_eq!(svg_pixel(&img, 3, 3)[3], 0, "origin vacated by offset");

    let flood = r##"<svg width="10" height="10" viewBox="0 0 10 10">
        <defs><filter id="f"><feFlood flood-color="#00ff00" flood-opacity="0.5"/></filter></defs>
        <rect x="2" y="2" width="4" height="4" fill="#ff0000" filter="url(#f)"/>
    </svg>"##;
    let img = decode_svg(flood, 10, 10);
    // Flood paints the whole filter region (default -10%..120% of bbox),
    // so pixels near the rect are green at 50% alpha.
    let p = svg_pixel(&img, 3, 3);
    assert!(p[1] > 200 && p[3] > 100, "flood green half alpha {p:?}");
}

#[test]
fn svg_filter_composite_blend_colormatrix_transfer() {
    // feComposite in: red source clipped by blue in2 alpha.
    let comp = r##"<svg width="20" height="20" viewBox="0 0 20 20">
        <defs><filter id="f" filterUnits="userSpaceOnUse" x="0" y="0" width="20" height="20">
            <feFlood flood-color="#0000ff" result="bg"/>
            <feComposite in="SourceGraphic" in2="bg" operator="in"/>
        </filter></defs>
        <rect x="2" y="2" width="16" height="16" fill="#ff0000" filter="url(#f)"/>
    </svg>"##;
    let img = decode_svg(comp, 20, 20);
    assert_eq!(svg_pixel(&img, 10, 10), [255, 0, 0, 255], "in keeps source inside in2");

    // feComposite out: source outside in2 => everything (in2 opaque everywhere) removed.
    let comp_out = r##"<svg width="20" height="20" viewBox="0 0 20 20">
        <defs><filter id="f" filterUnits="userSpaceOnUse" x="0" y="0" width="20" height="20">
            <feFlood flood-color="#0000ff" result="bg"/>
            <feComposite in="SourceGraphic" in2="bg" operator="out"/>
        </filter></defs>
        <rect x="2" y="2" width="16" height="16" fill="#ff0000" filter="url(#f)"/>
    </svg>"##;
    let img = decode_svg(comp_out, 20, 20);
    assert_eq!(svg_pixel(&img, 10, 10)[3], 0, "out removes source where in2 opaque");

    // feBlend multiply: bluing 50% grey over white => grey.
    let blend = r##"<svg width="10" height="10" viewBox="0 0 10 10">
        <defs><filter id="f" filterUnits="userSpaceOnUse" x="0" y="0" width="10" height="10">
            <feFlood flood-color="#808080" result="bg"/>
            <feBlend in="SourceGraphic" in2="bg" mode="multiply"/>
        </filter></defs>
        <rect width="10" height="10" fill="#ffffff" filter="url(#f)"/>
    </svg>"##;
    let img = decode_svg(blend, 10, 10);
    let p = svg_pixel(&img, 5, 5);
    assert!(p[0] > 100 && p[0] < 170 && p[3] == 255, "multiply white*grey={p:?}");

    // feColorMatrix saturate=0 => grey (luminance weights).
    let gray = r##"<svg width="10" height="10" viewBox="0 0 10 10">
        <defs><filter id="f"><feColorMatrix type="saturate" values="0"/></filter></defs>
        <rect width="10" height="10" fill="#ff0000" filter="url(#f)"/>
    </svg>"##;
    let img = decode_svg(gray, 10, 10);
    let p = svg_pixel(&img, 5, 5);
    // linearRGB: 0.213 (sRGB red=1 -> linear 1) -> linear_to_srgb =
    // ~0.498*255 = 127. In sRGB interpolation it would be 0.213*255 ~ 54.
    assert!((p[0] as i32 - p[1] as i32).abs() <= 3 && p[0] > 110 && p[0] < 145, "desaturated red {p:?}");

    // feColorMatrix luminanceToAlpha: red => alpha ~ 0.2125*255.
    let lta = r##"<svg width="10" height="10" viewBox="0 0 10 10">
        <defs><filter id="f"><feColorMatrix type="luminanceToAlpha"/></filter></defs>
        <rect width="10" height="10" fill="#ff0000" filter="url(#f)"/>
    </svg>"##;
    let img = decode_svg(lta, 10, 10);
    let p = svg_pixel(&img, 5, 5);
    assert!(p[3] > 40 && p[3] < 70, "luminanceToAlpha alpha {p:?}");

    // feComponentTransfer linear slope 0.5 intercept 0 on red channel.
    let ct = r##"<svg width="10" height="10" viewBox="0 0 10 10">
        <defs><filter id="f"><feComponentTransfer>
            <feFuncR type="linear" slope="0.5"/>
        </feComponentTransfer></filter></defs>
        <rect width="10" height="10" fill="#ff0000" filter="url(#f)"/>
    </svg>"##;
    let img = decode_svg(ct, 10, 10);
    let p = svg_pixel(&img, 5, 5);
    // linearRGB: slope 0.5 on linear 1.0 -> 0.5 -> sRGB ~0.735*255 = 188.
    // (sRGB interpolation would give 128.)
    assert!(p[0] > 170 && p[0] < 205, "halved red {p:?}");
}

#[test]
fn svg_filter_merge_morphology_tile_and_region() {
    // feMerge: blue offset copy under source.
    let merge = r##"<svg width="20" height="20" viewBox="0 0 20 20">
        <defs><filter id="f" filterUnits="userSpaceOnUse" x="0" y="0" width="20" height="20">
            <feOffset in="SourceGraphic" dx="4" dy="0" result="off"/>
            <feMerge><feMergeNode in="off"/><feMergeNode in="SourceGraphic"/></feMerge>
        </filter></defs>
        <rect x="2" y="8" width="4" height="4" fill="#ff0000" filter="url(#f)"/>
    </svg>"##;
    let img = decode_svg(merge, 20, 20);
    assert_eq!(svg_pixel(&img, 3, 9), [255, 0, 0, 255], "source in merge");
    assert_eq!(svg_pixel(&img, 7, 9), [255, 0, 0, 255], "offset copy in merge");

    // feMorphology dilate grows the rect.
    let morph = r##"<svg width="20" height="20" viewBox="0 0 20 20">
        <defs><filter id="f" filterUnits="userSpaceOnUse" x="0" y="0" width="20" height="20">
            <feMorphology operator="dilate" radius="2"/>
        </filter></defs>
        <rect x="8" y="8" width="4" height="4" fill="#ff0000" filter="url(#f)"/>
    </svg>"##;
    let img = decode_svg(morph, 20, 20);
    assert_eq!(svg_pixel(&img, 6, 10), [255, 0, 0, 255], "dilated left");
    assert_eq!(svg_pixel(&img, 13, 10), [255, 0, 0, 255], "dilated right");
    assert_eq!(svg_pixel(&img, 5, 10)[3], 0, "beyond dilation radius");

    // Filter region clips output: offset result outside region is cut.
    let clipped = r##"<svg width="20" height="20" viewBox="0 0 20 20">
        <defs><filter id="f" filterUnits="userSpaceOnUse" x="0" y="0" width="10" height="20">
            <feOffset dx="8" dy="0"/>
        </filter></defs>
        <rect x="2" y="8" width="4" height="4" fill="#ff0000" filter="url(#f)"/>
    </svg>"##;
    let img = decode_svg(clipped, 20, 20);
    // Offset rect lands at x=10..13 but region is width=10 (x<10), so
    // the whole shifted rect is clipped away.
    assert_eq!(svg_pixel(&img, 11, 9)[3], 0, "offset result outside region clipped");
    assert_eq!(svg_pixel(&img, 9, 9)[3], 0, "unshifted origin vacated");
}

#[test]
fn svg_filter_unsupported_primitives_diagnostic() {
    for prim in ["<feTurbulence/>", "<feDisplacementMap scale=\"5\"/>", "<feDiffuseLighting/>"] {
        let svg = format!(
            r##"<svg width="10" height="10"><defs><filter id="f">{prim}</filter></defs><rect width="10" height="10" fill="red" filter="url(#f)"/></svg>"##
        );
        let (_img, diags) = decode_svg_bytes_with_diagnostics(svg.as_bytes(), Some(10), Some(10)).unwrap();
        assert!(diags.iter().any(|d| d.contains("not supported")), "{prim} {diags:?}");
    }
    // Supported Gaussian blur now decodes cleanly (replaces old error expectation).
    let svg = br##"<svg width="10" height="10"><defs><filter id="f"><feGaussianBlur stdDeviation="2"/></filter></defs><rect width="10" height="10" fill="red" filter="url(#f)"/></svg>"##;
    let img = decode_svg_bytes_with_size(svg, 10, 10).unwrap();
    assert_eq!(img.width, 10);
    assert!(img.rgba.chunks_exact(4).any(|p| p[3] > 0), "blurred red has alpha");
    let mut limits = ImageDecodeLimits::default();
    limits.max_dimension = 4;
    assert!(decode_svg_bytes_with_limits(svg, &limits).is_err());
}

#[test]
fn svg_mask_luminance_vs_alpha_and_units() {
    // Blue mask shape: luminance ~0.072 => almost hidden; alpha => visible.
    let lum = r##"<svg width="20" height="20" viewBox="0 0 20 20">
        <defs><mask id="m" maskUnits="userSpaceOnUse" x="0" y="0" width="20" height="20">
            <rect x="4" y="4" width="12" height="12" fill="#0000ff" fill-opacity="0.9"/>
        </mask></defs>
        <rect width="20" height="20" fill="#ff8800" mask="url(#m)"/>
    </svg>"##;
    let img = decode_svg(lum, 20, 20);
    let p = svg_pixel(&img, 10, 10);
    // luminance*alpha = 0.0721*0.9 ≈ 0.065 => alpha ≈ 17
    assert!(p[3] < 40, "luminance mask dims blue shape {p:?}");

    let alpha_m = r##"<svg width="20" height="20" viewBox="0 0 20 20">
        <defs><mask id="m" mask-type="alpha" maskUnits="userSpaceOnUse" x="0" y="0" width="20" height="20">
            <rect x="4" y="4" width="12" height="12" fill="#0000ff" fill-opacity="0.9"/>
        </mask></defs>
        <rect width="20" height="20" fill="#ff8800" mask="url(#m)"/>
    </svg>"##;
    let img = decode_svg(alpha_m, 20, 20);
    let p = svg_pixel(&img, 10, 10);
    assert!(p[3] > 200, "alpha mask keeps blue shape {p:?}");
    assert_eq!(svg_pixel(&img, 1, 1)[3], 0, "outside mask tile");

    // Gradient mask content with transform: gradient red (lum .2125) vs white.
    let grad = r##"<svg width="20" height="20" viewBox="0 0 20 20">
        <defs>
            <linearGradient id="mg" x1="0" y1="0" x2="1" y2="0">
                <stop offset="0" stop-color="#ffffff"/><stop offset="1" stop-color="#ffffff" stop-opacity="0"/>
            </linearGradient>
            <mask id="m" maskUnits="userSpaceOnUse" maskContentUnits="userSpaceOnUse" x="0" y="0" width="20" height="20">
                <rect x="0" y="0" width="20" height="20" fill="url(#mg)" transform="translate(0,0)"/>
            </mask>
        </defs>
        <rect width="20" height="20" fill="#ff0000" mask="url(#m)"/>
    </svg>"##;
    let img = decode_svg(grad, 20, 20);
    let left = svg_pixel(&img, 1, 10);
    let right = svg_pixel(&img, 18, 10);
    assert!(left[3] > 200, "white gradient start visible {left:?}");
    assert!(right[3] < 60, "transparent gradient end hidden {right:?}");
}

#[test]
fn svg_radial_focal_and_elliptical_gradient() {
    // Focal shifted toward top-left: image brighter toward focal side.
    let focal = r##"<svg width="40" height="40" viewBox="0 0 40 40">
        <defs><radialGradient id="r" cx="50%" cy="50%" r="50%" fx="25%" fy="25%">
            <stop offset="0" stop-color="#ffffff"/><stop offset="1" stop-color="#000000"/>
        </radialGradient></defs>
        <rect width="40" height="40" fill="url(#r)"/>
    </svg>"##;
    let (_img, diags) = decode_svg_bytes_with_diagnostics(focal.as_bytes(), Some(40), Some(40)).unwrap();
    assert!(!diags.iter().any(|d| d.contains("focal")), "{diags:?}");
    let img = decode_svg(focal, 40, 40);
    let near = svg_pixel(&img, 10, 10);
    let far = svg_pixel(&img, 30, 30);
    assert!(near[0] > far[0] + 30, "focal side brighter near={near:?} far={far:?}");

    // Elliptical via gradientTransform scale(2,0.5) on a circle gradient.
    let ell = r##"<svg width="40" height="40" viewBox="0 0 40 40">
        <defs><radialGradient id="r" cx="50%" cy="50%" r="25%" gradientTransform="translate(20 20) scale(2 0.5) translate(-20 -20)">
            <stop offset="0" stop-color="#ffffff"/><stop offset="1" stop-color="#000000"/>
        </radialGradient></defs>
        <rect width="40" height="40" fill="url(#r)"/>
    </svg>"##;
    let img = decode_svg(ell, 40, 40);
    // Along major axis (x) at distance 15 from center: still bright-ish.
    let along_major = svg_pixel(&img, 35, 20);
    // Along minor axis (y) at distance 15: much darker (past edge).
    let along_minor = svg_pixel(&img, 20, 35);
    assert!(along_major[0] > along_minor[0] + 40, "ellipse major={along_major:?} minor={along_minor:?}");
}

#[test]
fn svg_rotated_text_has_no_diagnostic_and_paints() {
    if FontStore::new().is_empty() {
        return;
    }
    let rotated = r##"<svg width="60" height="60" viewBox="0 0 60 60">
        <text x="30" y="30" font-size="16" fill="#ff0000" text-anchor="middle" transform="rotate(90 30 30)">Hi</text>
    </svg>"##;
    let (_img, diags) = decode_svg_bytes_with_diagnostics(rotated.as_bytes(), Some(60), Some(60)).unwrap();
    assert!(!diags.iter().any(|d| d.contains("rotated")), "{diags:?}");
    let img = decode_svg(rotated, 60, 60);
    let red_pixels = img
        .rgba
        .chunks_exact(4)
        .filter(|px| px[0] > 150 && px[1] < 100 && px[3] > 32)
        .count();
    assert!(red_pixels > 10, "rotated text painted {red_pixels} px");
    // Rotated text should be concentrated vertically: bounding box taller
    // than wide (text runs top-to-bottom).
    let mut minx = i32::MAX; let mut maxx = i32::MIN;
    let mut miny = i32::MAX; let mut maxy = i32::MIN;
    for y in 0..img.height {
        for x in 0..img.width {
            let p = svg_pixel(&img, x, y);
            if p[0] > 150 && p[3] > 32 {
                minx = minx.min(x as i32); maxx = maxx.max(x as i32);
                miny = miny.min(y as i32); maxy = maxy.max(y as i32);
            }
        }
    }
    assert!(maxx >= minx && maxy >= miny, "bbox sane");
    let (bw, bh) = (maxx - minx + 1, maxy - miny + 1);
    assert!(bh >= bw, "rotated-90 text bbox {bw}x{bh} should be vertical");

    // Skewed text also paints without diagnostic.
    let skewed = r##"<svg width="60" height="40" viewBox="0 0 60 40">
        <text x="5" y="25" font-size="16" fill="#0000ff" transform="skewX(20)">Hi</text>
    </svg>"##;
    let (_img, diags) = decode_svg_bytes_with_diagnostics(skewed.as_bytes(), Some(60), Some(40)).unwrap();
    assert!(!diags.iter().any(|d| d.contains("rotated")), "{diags:?}");
    let img = decode_svg(skewed, 60, 40);
    let blue = img.rgba.chunks_exact(4).filter(|px| px[2] > 150 && px[3] > 32).count();
    assert!(blue > 5, "skewed text painted {blue} px");
}

#[test]
fn bidi_isolates_and_brackets_are_handled() {
    // Isolates and paired brackets must not panic and preserve visual order.
    let _ = decode_svg(
        r##"<svg width="10" height="10"><rect width="10" height="10" fill="red"/></svg>"##,
        10,
        10,
    );
    // Exercise through rich text layout if a system font exists.
    let mut store = FontStore::new();
    if store.is_empty() {
        return;
    }
    let style = TextStyle::new(16.0).rich_text(true);
    let layout = store.layout(&style, "abc (\u{05D0}\u{05D1}) \u{2067}\u{05D2}\u{2069} def");
    assert!(layout.width > 0.0);
    assert!(layout.glyphs.len() > 5);
}

#[test]
fn rich_text_inline_css_lists_alignment_and_background() {
    let spans = parse_rich_text(
        r##"<p align="center">Hello <span style="color:#ff0000;background-color:#00ff00;font-weight:bold;font-style:italic;font-size:20px;text-decoration:line-through">World</span></p><ul><li>One</li><li>Two</li></ul><ol><li>First</li></ol>"##,
    );
    let text: String = spans.iter().map(|s| s.text.as_str()).collect();
    assert!(text.contains("World"), "{text:?}");
    assert!(text.contains("\u{2022} One"), "{text:?}");
    assert!(text.contains("\u{2022} Two"), "{text:?}");
    assert!(text.contains("1. First"), "{text:?}");
    let world = spans.iter().find(|s| s.text.contains("World")).unwrap();
    assert_eq!(world.style.weight, 700);
    assert!(world.style.italic);
    assert_eq!(world.style.color, Some(kani_render::Color::rgb(255, 0, 0)));
    assert_eq!(
        world.style.background,
        Some(kani_render::Color::rgb(0, 255, 0))
    );
    assert_eq!(world.style.font_size, Some(20.0));
    assert!(world.style.strike);
    let center = spans
        .iter()
        .find(|s| s.style.text_align.is_some())
        .map(|s| s.style.text_align)
        .flatten();
    assert_eq!(center, Some(kani_render::HorizontalAlignment::Center));

    let mut store = FontStore::new();
    if store.is_empty() {
        return;
    }
    let style = TextStyle::new(16.0).text_format(TextFormat::RichText);
    let layout = store.layout(&style, r##"<p align="right"><b>Bold</b> <span style="background-color:#0000ff;font-size:24px">big</span></p>"##);
    assert!(layout.glyphs.iter().any(|g| g.background.is_some()));
    assert!(layout
        .glyphs
        .iter()
        .any(|g| g.background == Some(kani_render::Color::rgb(0, 0, 255))));
    assert!(layout
        .line_alignments
        .iter()
        .any(|a| *a == kani_render::HorizontalAlignment::Right));
    assert!(layout.glyphs.iter().any(|g| (g.font_size - 24.0).abs() < 1e-3));
}

fn synthetic_bitmap(w: u32, h: u32, alpha: u8) -> GlyphBitmap {
    GlyphBitmap {
        width: w,
        height: h,
        left: 0,
        top: 0,
        advance: w as f32,
        alpha: vec![alpha; (w * h) as usize],
    }
}

fn synthetic_key(id: u16) -> GlyphCacheKey {
    GlyphCacheKey {
        font: fontdb::ID::dummy(),
        glyph_id: id,
        size_q: 16 * 64,
        subpixel_x: 0,
        subpixel_y: 0,
    }
}

#[test]
fn glyph_atlas_tracks_incremental_dirty_subrectangles() {
    let mut atlas = GlyphAtlas::with_budget(64, 64, 64 * 64 * 4);
    let bitmap = synthetic_bitmap(8, 8, 200);
    let first = atlas.insert(synthetic_key(1), &bitmap).unwrap();
    let bounds = atlas.pending_dirty_bounds().unwrap();
    assert_eq!(bounds, (first.x, first.y, first.width, first.height));
    atlas.mark_uploaded();
    assert!(!atlas.is_dirty());
    assert_eq!(atlas.uploaded_pixels(), 64);
    assert_eq!(atlas.upload_count(), 1);

    let second = atlas.insert(synthetic_key(2), &bitmap).unwrap();
    let bounds = atlas.pending_dirty_bounds().unwrap();
    assert_eq!((bounds.2, bounds.3), (8, 8));
    assert!(second.x > first.x);
    assert_eq!(bounds, (second.x, second.y, 8, 8));
    atlas.mark_uploaded();
    assert_eq!(atlas.uploaded_pixels(), 128);
    assert_eq!(atlas.upload_count(), 2);
    // Two small glyph uploads must stay far below full-page uploads.
    assert!(atlas.uploaded_pixels() < atlas.width() as u64 * atlas.height() as u64);

    // Reinserting an existing glyph does not dirty the atlas or upload.
    let before = atlas.uploaded_pixels();
    atlas.insert(synthetic_key(2), &bitmap).unwrap();
    assert!(!atlas.is_dirty());
    assert_eq!(atlas.pending_dirty_bounds(), None);
    atlas.mark_uploaded();
    assert_eq!(atlas.uploaded_pixels(), before);
}
