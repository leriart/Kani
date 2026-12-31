use kani_render::Color;

fn approx(a: Color, b: Color) {
    assert!((a.r - b.r).abs() < 1e-4, "r: {a:?} != {b:?}");
    assert!((a.g - b.g).abs() < 1e-4, "g: {a:?} != {b:?}");
    assert!((a.b - b.b).abs() < 1e-4, "b: {a:?} != {b:?}");
    assert!((a.a - b.a).abs() < 1e-4, "a: {a:?} != {b:?}");
}

#[test]
fn parse_rgb_and_rgba_strings_with_alpha() {
    approx(
        Color::parse("rgb(255, 128, 0)").unwrap(),
        Color::rgb(255, 128, 0),
    );
    approx(
        Color::parse("rgba(255, 128, 0, 0.25)").unwrap(),
        Color::new(1.0, 128.0 / 255.0, 0.0, 0.25),
    );
    approx(
        Color::parse("rgba(0, 255, 255, 0.5)").unwrap(),
        Color::new(0.0, 1.0, 1.0, 0.5),
    );
    // Percentage channels and alpha.
    approx(
        Color::parse("rgb(100%, 50%, 0%)").unwrap(),
        Color::new(1.0, 0.5, 0.0, 1.0),
    );
    approx(
        Color::parse("rgba(100%, 0%, 0%, 50%)").unwrap(),
        Color::new(1.0, 0.0, 0.0, 0.5),
    );
    // 0-255 alpha fallback.
    approx(
        Color::parse("rgba(255, 0, 0, 128)").unwrap(),
        Color::rgba(255, 0, 0, 128),
    );
}

#[test]
fn parse_hsl_and_hsla_strings() {
    approx(
        Color::parse("hsl(120, 100%, 50%)").unwrap(),
        Color::rgb(0, 255, 0),
    );
    approx(
        Color::parse("hsla(240, 100%, 50%, 0.25)").unwrap(),
        Color::new(0.0, 0.0, 1.0, 0.25),
    );
    approx(
        Color::parse("hsl(0, 1, 0.5)").unwrap(),
        Color::rgb(255, 0, 0),
    );
    approx(
        Color::parse("hsl(120deg, 100%, 50%)").unwrap(),
        Color::rgb(0, 255, 0),
    );
    approx(
        Color::parse("hsl(0.5turn, 100%, 50%)").unwrap(),
        Color::rgb(0, 255, 255),
    );
}

#[test]
fn parse_existing_hex_and_named_still_work_alongside_functions() {
    approx(Color::parse("#f80").unwrap(), Color::rgb(255, 136, 0));
    approx(
        Color::parse("#80ff0000").unwrap(),
        Color::rgba(255, 0, 0, 128),
    );
    approx(Color::parse("transparent").unwrap(), Color::TRANSPARENT);
    assert!(Color::parse("rgb(1, 2)").is_err());
    assert!(Color::parse("hsl(120, 50%)").is_err());
    assert!(Color::parse("lab(1, 2, 3)").is_err());
    assert!(Color::parse("rgba(1, 2, 3, 4").is_err());
}
