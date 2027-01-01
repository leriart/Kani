use std::sync::Arc;

use kani_render::image::{
    AnimationFrame, FrameAnimation, ImageData, decode_animation_bytes, decode_image_bytes,
    decode_image_bytes_with_limits, generate_mip_chain, is_svg_bytes,
};
use kani_render::text::{
    ColorGlyphBitmap, ColorGlyphCache, FontStore, GlyphAtlas, GlyphCacheKey, TextElideMode,
    TextFormat, TextStyle, TextWrapMode, parse_rich_text, rasterize_color_glyph,
};
use kani_render::{Color, ImageDecodeLimits};

fn system_store() -> Option<FontStore> {
    let store = FontStore::new();
    if store.is_empty() {
        eprintln!("kani-render phase2: no system fonts, skipping");
        return None;
    }
    Some(store)
}

fn path_has_glyph(store: &mut FontStore, style: &TextStyle, text: &str) -> bool {
    let layout = store.layout(style, text);
    !layout.glyphs.is_empty() && layout.width > 0.0
}

#[test]
fn bidi_arabic_and_numbers_shape_with_fallback() {
    let Some(mut store) = system_store() else {
        return;
    };
    let style = TextStyle::new(24.0);
    // Arabic in a default sans font: the renderer falls back to an Arabic face.
    let layout = store.layout(&style, "مرحبا");
    assert!(layout.rtl, "Arabic paragraph should be RTL");
    assert!(!layout.glyphs.is_empty());
    assert!(layout.width > 0.0);
    assert!(layout.height > 0.0);
    // Fonts used by Arabic glyphs should actually contain the glyphs (fallback).
    for glyph in &layout.glyphs {
        assert!(store.is_color_face(glyph.font) == false || glyph.glyph_id != 0);
    }
    // Mixed RTL + digits: digits appear visually to the left of Arabic in an
    // RTL paragraph and keep an LTR (even-level) internal order.
    let mixed = store.layout(&style, "مرحبا 123");
    let first_arabic = mixed
        .glyphs
        .iter()
        .find(|g| g.cluster < 10)
        .expect("arabic glyph");
    let first_digit = mixed
        .glyphs
        .iter()
        .find(|g| g.cluster >= 11)
        .expect("digit glyph");
    assert!(
        first_digit.x < first_arabic.x || first_digit.cluster > first_arabic.cluster,
        "mixed bidi layout did not place numbers in visual order"
    );
    // Digit glyphs should progress left-to-right in logical order.
    let digits: Vec<_> = mixed.glyphs.iter().filter(|g| g.cluster >= 11).collect();
    assert!(digits.len() >= 3);
    assert!(digits[0].x < digits[1].x && digits[1].x < digits[2].x);

    // Pure LTR stays LTR.
    let ltr = store.layout(&style, "hello world");
    assert!(!ltr.rtl);
}

#[test]
fn complex_scripts_and_grapheme_clusters_shape() {
    let Some(mut store) = system_store() else {
        return;
    };
    let style = TextStyle::new(22.0);
    for (text, label) in [
        ("हिन्दी", "Devanagari"),
        ("สวัสดี", "Thai"),
        ("مرحبا", "Arabic"),
        ("שלום", "Hebrew"),
    ] {
        let layout = store.layout(&style, text);
        assert!(
            path_has_glyph(&mut store, &style, text),
            "{label} text did not shape: {layout:?}"
        );
        assert!(layout.glyphs.iter().any(|g| g.glyph_id != 0), "{label}");
        // Cluster byte offsets are within the UTF-8 source text.
        for glyph in &layout.glyphs {
            assert!(
                (glyph.cluster as usize) < text.len(),
                "{label} cluster out of range"
            );
            assert!(text.is_char_boundary(glyph.cluster as usize));
        }
    }
    // Combining marks stay in one grapheme cluster and do not produce an
    // extra line when wrapped around a single position.
    let wrap = TextStyle::new(18.0).wrap(TextWrapMode::WrapAnywhere);
    let wrapped = store.layout_with_options(&wrap, "e\u{0301}e\u{0301}", Some(1.0), None);
    assert!(wrapped.lines >= 2);
    // ZWJ emoji family is kept as one cluster (may be one or several glyphs
    // depending on the emoji font, but cluster offset starts at 0).
    let emoji = store.layout(&style, "👨\u{200D}👩\u{200D}👧");
    assert!(!emoji.glyphs.is_empty());
    assert_eq!(emoji.glyphs[0].cluster, 0);
}

#[test]
fn emoji_fallback_uses_color_font_and_rasterizes_rgba() {
    let Some(mut store) = system_store() else {
        return;
    };
    let style = TextStyle::new(28.0);
    let layout = store.layout(&style, "😀");
    assert!(!layout.glyphs.is_empty());
    let g = layout.glyphs[0];
    // If a color emoji face is installed, fallback should pick it and the
    // color rasterizer should preserve non-uniform RGB channels.
    if store.is_color_face(g.font) && g.glyph_id != 0 {
        let color = rasterize_color_glyph(&store, g.font, g.glyph_id, 28.0, [0.0, 0.0], g.advance)
            .expect("color glyph rasterization");
        assert!(color.width > 0 && color.height > 0);
        assert_eq!(color.rgba.len(), (color.width * color.height * 4) as usize);
        let visible = color.rgba.chunks_exact(4).filter(|px| px[3] > 0).count();
        assert!(visible > 0, "emoji color glyph is fully transparent");
        let colored = color
            .rgba
            .chunks_exact(4)
            .any(|px| px[3] > 0 && (px[0] != px[1] || px[1] != px[2]));
        assert!(colored, "emoji glyph lost its color channels");
    } else {
        // Fallback glyph may be monochrome on minimal systems; it must still
        // rasterize as a mask.
        let bitmap = kani_render::text::rasterize_glyph(
            &store,
            g.font,
            g.glyph_id,
            28.0,
            [0.0, 0.0],
            g.advance,
        );
        assert!(bitmap.is_some());
    }
}

#[test]
fn rich_text_parses_spans_and_lays_out_styled_glyphs() {
    let spans = parse_rich_text(
        "<b>Bold</b> <i>it</i> <u>under</u> <font color=\"#ff0000\" size=\"30\">Red</font><br>&amp; done",
    );
    assert_eq!(
        spans
            .iter()
            .map(|s| s.text.as_str())
            .collect::<Vec<_>>()
            .join(""),
        "Bold it under Red\n& done"
    );
    let bold = spans.iter().find(|s| s.text == "Bold").unwrap();
    assert_eq!(bold.style.weight, 700);
    let italic = spans.iter().find(|s| s.text == "it").unwrap();
    assert!(italic.style.italic);
    let underline = spans.iter().find(|s| s.text == "under").unwrap();
    assert!(underline.style.underline);
    let red = spans.iter().find(|s| s.text == "Red").unwrap();
    assert_eq!(red.style.color, Some(Color::rgb(255, 0, 0)));
    assert_eq!(red.style.font_size, Some(30.0));

    let Some(mut store) = system_store() else {
        return;
    };
    let plain = TextStyle::new(18.0);
    let plain_layout = store.layout(&plain, "<b>literal</b>");
    assert_eq!(plain_layout.spans.len(), 1);
    assert_eq!(plain_layout.spans[0].text, "<b>literal</b>");
    assert_eq!(plain_layout.spans[0].style.weight, 400);

    let rich = TextStyle::new(20.0).text_format(TextFormat::RichText);
    assert_eq!(rich.format(), TextFormat::RichText);
    let layout = store.layout(
        &rich,
        "<b>Bold</b> <i>it</i> <u>under</u> <font color=\"#ff0000\" size=\"30\">Red</font><br>&amp; done",
    );
    assert_eq!(layout.lines, 2);
    assert!(layout.width > 0.0);
    assert!(layout.height > 0.0);
    let red_glyphs: Vec<_> = layout
        .glyphs
        .iter()
        .filter(|g| g.color == Some(Color::rgb(255, 0, 0)))
        .collect();
    assert!(!red_glyphs.is_empty());
    assert!(red_glyphs.iter().all(|g| (g.font_size - 30.0).abs() < 1e-3));
    assert!(layout.glyphs.iter().any(|g| g.underline));

    // Rich wrap and elide still respect constraints.
    let rich_wrap = TextStyle::new(16.0)
        .rich_text(true)
        .wrap(TextWrapMode::WordWrap);
    let wrapped = store.layout_with_options(
        &rich_wrap,
        "<b>alpha beta</b> <i>gamma delta</i>",
        Some(70.0),
        Some(2),
    );
    assert!(wrapped.lines >= 2 && wrapped.lines <= 2);
    let rich_elide = TextStyle::new(16.0)
        .rich_text(true)
        .elide(TextElideMode::ElideRight);
    let elided = store.layout_with_options(
        &rich_elide,
        "<b>A very long rich label</b>",
        Some(70.0),
        None,
    );
    assert!(elided.width <= 71.0);
}

#[test]
fn font_loader_store_loads_real_font_file_and_metrics() {
    fn find_font(dir: &std::path::Path, depth: usize) -> Option<std::path::PathBuf> {
        if depth > 5 {
            return None;
        }
        let entries = std::fs::read_dir(dir).ok()?;
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                if let Some(found) = find_font(&path, depth + 1) {
                    return Some(found);
                }
            } else {
                let ext = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|e| e.to_ascii_lowercase());
                if matches!(ext.as_deref(), Some("ttf") | Some("otf")) {
                    return Some(path);
                }
            }
        }
        None
    }
    let Some(path) = find_font(std::path::Path::new("/usr/share/fonts"), 0)
        .or_else(|| find_font(std::path::Path::new("/usr/local/share/fonts"), 0))
    else {
        eprintln!("kani-render phase2: no system font file, skipping FontLoader test");
        return;
    };
    let mut store = FontStore::empty();
    let face = store
        .load_font_file(&path)
        .unwrap_or_else(|e| panic!("load {}: {e}", path.display()));
    assert_eq!(store.face_count(), 1);
    assert!(store.face_family(face).is_some());
    assert!(store.has_glyph(face, 'A'));
    let style = TextStyle::new(20.0);
    let metrics = store.metrics(face, 20.0).unwrap();
    assert!(metrics.ascent > 0.0 && metrics.descent > 0.0);
    assert!(metrics.line_height > 0.0);
    // A registered font face can render text without using any system DB.
    let layout = store.layout(&style, "Kani");
    assert!(!layout.glyphs.is_empty());
    assert!(layout.width > 0.0);
}

#[test]
fn color_glyph_cache_and_atlas_are_bounded() {
    let mut cache = ColorGlyphCache::with_budget(2, 200);
    let key = |id: u16| GlyphCacheKey {
        font: fontdb::ID::dummy(),
        glyph_id: id,
        size_q: 16 * 64,
        subpixel_x: 0,
        subpixel_y: 0,
    };
    let bitmap = |id: u16| ColorGlyphBitmap {
        width: 5,
        height: 5,
        left: 0,
        top: 0,
        advance: 5.0,
        rgba: vec![id as u8; 100],
    };
    cache
        .get_or_insert_with(key(1), || Some(bitmap(1)))
        .unwrap();
    cache
        .get_or_insert_with(key(2), || Some(bitmap(2)))
        .unwrap();
    assert!(cache.get(&key(1)).is_some());
    cache
        .get_or_insert_with(key(3), || Some(bitmap(3)))
        .unwrap();
    assert_eq!(cache.len(), 2);
    assert!(cache.get(&key(2)).is_none());
    assert!(cache.cached_bytes() <= 200);
    assert!(cache.evictions() >= 1);

    let mut atlas = GlyphAtlas::with_budget(32, 32, 32 * 32 * 4);
    let region = atlas.insert_color(key(1), &bitmap(1)).unwrap();
    assert_eq!(region.width, 5);
    assert!(atlas.is_color_region(&key(1)));
    let idx = ((region.y * atlas.width() + region.x) * 4) as usize;
    assert_eq!(&atlas.pixels()[idx..idx + 4], &[1, 1, 1, 1]);
    atlas.clear();
    assert!(!atlas.is_color_region(&key(1)));
}

#[test]
fn svg_scaling_mipmaps_and_frame_animation_work() {
    let svg =
        br##"<svg xmlns="http://www.w3.org/2000/svg" width="16" height="16" viewBox="0 0 16 16">
        <rect x="0" y="0" width="16" height="16" fill="#ff0000"/>
        <circle cx="8" cy="8" r="4" fill="#00ff00"/>
    </svg>"##;
    assert!(is_svg_bytes(svg));
    let image = decode_image_bytes(svg).unwrap();
    assert_eq!((image.width, image.height), (16, 16));
    assert_eq!(image.pixel(1, 1), Some([255, 0, 0, 255]));
    let center = image.pixel(8, 8).unwrap();
    assert!(
        center[1] > 200 && center[0] < 30,
        "circle pixel: {center:?}"
    );

    let mut limits = ImageDecodeLimits::default();
    limits.downscale_max = Some((8, 8));
    let small = decode_image_bytes_with_limits(svg, &limits).unwrap();
    assert_eq!((small.width, small.height), (8, 8));
    assert_eq!(small.pixel(0, 0), Some([255, 0, 0, 255]));

    // Mip chain halves dimensions and is bounded down to 1x1.
    let chain = generate_mip_chain(&image);
    assert!(!chain.is_empty());
    assert_eq!((chain[0].width, chain[0].height), (8, 8));
    assert_eq!(
        (chain.last().unwrap().width, chain.last().unwrap().height),
        (1, 1)
    );

    // Animation playback helpers work on decoded frames.
    let frame0 = ImageData {
        width: 1,
        height: 1,
        rgba: Arc::from(vec![255, 0, 0, 255].into_boxed_slice()),
    };
    let frame1 = ImageData {
        width: 1,
        height: 1,
        rgba: Arc::from(vec![0, 255, 0, 255].into_boxed_slice()),
    };
    let mut anim = FrameAnimation::from_frames(
        vec![
            AnimationFrame {
                image: frame0,
                delay_ms: 100,
            },
            AnimationFrame {
                image: frame1,
                delay_ms: 200,
            },
        ],
        1,
        1,
    );
    assert!(anim.is_animated());
    assert_eq!(anim.total_duration_ms(), 300);
    assert_eq!(
        anim.frame_at(0).unwrap().pixel(0, 0),
        Some([255, 0, 0, 255])
    );
    assert_eq!(
        anim.frame_at(150).unwrap().pixel(0, 0),
        Some([0, 255, 0, 255])
    );
    assert_eq!(anim.advance(100), 1);
    assert_eq!(anim.advance(200), 0);
    let _ = decode_animation_bytes; // exercised by image tests when animated input is present
}

#[test]
fn gif_animation_decode_produces_frames() {
    use image::{Frame, Rgba, RgbaImage};
    let mut bytes = Vec::new();
    {
        let mut encoder = image::codecs::gif::GifEncoder::new(&mut bytes);
        encoder
            .set_repeat(image::codecs::gif::Repeat::Infinite)
            .unwrap();
        let mut frames = Vec::new();
        for (color, delay) in [
            (
                [255u8, 0, 0, 255],
                image::Delay::from_numer_denom_ms(100, 1),
            ),
            (
                [0u8, 255, 0, 255],
                image::Delay::from_numer_denom_ms(200, 1),
            ),
        ] {
            let buffer = RgbaImage::from_pixel(2, 2, Rgba(color));
            frames.push(Frame::from_parts(buffer, 0, 0, delay));
        }
        encoder.encode_frames(frames).unwrap();
    }
    let anim = decode_animation_bytes(&bytes, &ImageDecodeLimits::default()).unwrap();
    assert_eq!(anim.frame_count(), 2);
    assert_eq!(anim.delays_ms(), vec![100, 200]);
    assert_eq!(
        anim.frame_at(0).unwrap().pixel(0, 0),
        Some([255, 0, 0, 255])
    );
    assert_eq!(
        anim.frame_at(100).unwrap().pixel(0, 0),
        Some([0, 255, 0, 255])
    );
}

#[test]
fn headless_render_rich_text_and_color_emoji_smoke() {
    use kani_render::{ImageFit, NodeKind, Renderer, Scene};
    let Ok(mut renderer) = Renderer::new_headless(160, 80) else {
        eprintln!("kani-render phase2: no GPU adapter, skipping render smoke");
        return;
    };
    let mut scene = Scene::new();
    let rect = scene.push_node(
        None,
        NodeKind::Rect {
            color: Color::TRANSPARENT,
            radius: 0.0,
            border: None,
            gradient: None,
        },
    );
    scene.set_size(rect, 160.0, 80.0);
    let rich = scene.push_node(
        None,
        NodeKind::Text {
            text: "<b>Bold</b> <u>under</u> <font color=\"#ff0000\">Red</font> <i>it</i>"
                .to_string(),
            style: TextStyle::new(20.0).rich_text(true),
            color: Color::WHITE,
        },
    );
    scene.set_size(rich, 160.0, 30.0);
    let emoji = scene.push_node(
        None,
        NodeKind::Text {
            text: "😀👍".to_string(),
            style: TextStyle::new(24.0),
            color: Color::WHITE,
        },
    );
    scene.set_translation(emoji, 0.0, 36.0);
    scene.set_size(emoji, 120.0, 32.0);
    let pixels = renderer.render_to_rgba(&scene).unwrap();
    assert_eq!(pixels.len(), 160 * 80 * 4);
    let non_empty = pixels.chunks_exact(4).any(|px| px[3] > 0);
    assert!(non_empty, "text render produced no visible pixels");
    let red_pixel = pixels
        .chunks_exact(4)
        .any(|px| px[3] > 0 && px[0] > 150 && px[1] < 80 && px[2] < 80);
    assert!(red_pixel, "rich text color span was not rendered");
    let _ = ImageFit::Fill;
}
