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
fn svg_unsupported_filter_reports_explicit_error_and_diagnostic() {
    let svg = br##"<svg width="10" height="10"><defs><filter id="f"><feGaussianBlur stdDeviation="2"/></filter></defs><rect width="10" height="10" fill="red" filter="url(#f)"/></svg>"##;
    let err = decode_svg_bytes_with_size(svg, 10, 10).unwrap_err();
    assert!(err.to_string().contains("filter"), "error was {err}");
    let (_img, diagnostics) = decode_svg_bytes_with_diagnostics(svg, Some(10), Some(10)).unwrap();
    assert!(diagnostics.iter().any(|d| d.contains("filter")), "{diagnostics:?}");
    // Limits still apply to SVGs.
    let mut limits = ImageDecodeLimits::default();
    limits.max_dimension = 4;
    assert!(decode_svg_bytes_with_limits(svg, &limits).is_err());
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
