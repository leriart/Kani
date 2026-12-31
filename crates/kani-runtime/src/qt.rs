//! Generic Qt global namespace (`Qt.*`) and additional QML globals.

use std::collections::BTreeMap;

use qml_runtime::{Engine, ObjectId, QmlValue, TypeMetadata};
use qml_syntax::PropertyKind;

pub fn install_qt_singleton(engine: &mut Engine) -> ObjectId {
    let mut meta = TypeMetadata::new("Qt");
    for (name, value) in qt_constants() {
        meta = meta.with_property(name, PropertyKind::Var, value);
    }
    engine.register_type(meta.clone());
    let qt = engine.create_object("Qt", None);
    for (name, value) in qt_constants() {
        let _ = engine.set_property(qt, &name, value);
    }
    engine.install_singleton("Qt", qt);

    let resolved = |engine: &mut Engine, _object: ObjectId, args: &[QmlValue]| {
        let path = args.first().map(QmlValue::to_js_string).unwrap_or_default();
        if path.starts_with("file:") || path.starts_with("http:") || path.starts_with("qrc:") {
            return QmlValue::String(path);
        }
        let base = engine
            .current_base_dir()
            .or_else(|| engine.shell_root().map(|p| p.to_path_buf()))
            .unwrap_or_default();
        let full = if path.starts_with('/') {
            std::path::PathBuf::from(path)
        } else {
            base.join(path)
        };
        let full = std::fs::canonicalize(&full).unwrap_or(full);
        QmlValue::String(format!("file://{}", full.display()))
    };
    engine.register_native_method(qt, "resolvedUrl", {
        let resolved = resolved.clone();
        move |engine, object, args| Ok(resolved(engine, object, args))
    });
    engine.register_native_method(qt, "callLater", |_engine, _object, _args| {
        Ok(QmlValue::Undefined)
    });
    engine.register_native_method(qt, "binding", |_engine, _object, _args| {
        Ok(QmlValue::Undefined)
    });
    engine.register_native_method(qt, "quit", |_engine, _object, _args| {
        Ok(QmlValue::Undefined)
    });
    engine.register_native_method(qt, "exit", |_engine, _object, _args| {
        Ok(QmlValue::Undefined)
    });
    engine.register_native_method(qt, "alpha", |_engine, _object, args| {
        let color = args.first().map(QmlValue::to_js_string).unwrap_or_default();
        let alpha = args.get(1).and_then(QmlValue::as_f64).unwrap_or(1.0);
        Ok(QmlValue::String(with_alpha(&color, alpha)))
    });
    engine.register_native_method(qt, "darker", |_engine, _object, args| {
        let color = args.first().map(QmlValue::to_js_string).unwrap_or_default();
        let factor = args.get(1).and_then(QmlValue::as_f64).unwrap_or(2.0);
        Ok(QmlValue::String(scale_color(&color, 1.0 / factor.max(0.001))))
    });
    engine.register_native_method(qt, "lighter", |_engine, _object, args| {
        let color = args.first().map(QmlValue::to_js_string).unwrap_or_default();
        let factor = args.get(1).and_then(QmlValue::as_f64).unwrap_or(1.5);
        Ok(QmlValue::String(scale_color(&color, factor.max(0.001))))
    });
    engine.register_native_method(qt, "rgba", |_engine, _object, args| {
        let channel = |i: usize| args.get(i).and_then(QmlValue::as_f64).unwrap_or(0.0);
        let (r, g, b, a) = (channel(0), channel(1), channel(2), channel(3));
        Ok(QmlValue::String(format_rgba(r, g, b, a)))
    });
    engine.register_native_method(qt, "hsla", |_engine, _object, args| {
        let h = args.first().and_then(QmlValue::as_f64).unwrap_or(0.0);
        let s = args.get(1).and_then(QmlValue::as_f64).unwrap_or(0.0);
        let l = args.get(2).and_then(QmlValue::as_f64).unwrap_or(0.0);
        let a = args.get(3).and_then(QmlValue::as_f64).unwrap_or(1.0);
        let (r, g, b) = hsl_to_rgb(h, s, l);
        Ok(QmlValue::String(format_rgba(r, g, b, a)))
    });
    for method in ["rect", "point", "size", "vector2d", "vector4d", "matrix4x4"] {
        engine.register_native_method(qt, method, move |_engine, _object, args| {
            let mut map = BTreeMap::new();
            match method {
                "rect" => {
                    let keys = ["x", "y", "width", "height"];
                    for (i, key) in keys.iter().enumerate() {
                        map.insert(
                            (*key).to_string(),
                            QmlValue::Number(args.get(i).and_then(QmlValue::as_f64).unwrap_or(0.0)),
                        );
                    }
                }
                "size" => {
                    let keys = ["width", "height"];
                    for (i, key) in keys.iter().enumerate() {
                        map.insert(
                            (*key).to_string(),
                            QmlValue::Number(args.get(i).and_then(QmlValue::as_f64).unwrap_or(0.0)),
                        );
                    }
                }
                "point" | "vector2d" => {
                    let keys = ["x", "y"];
                    for (i, key) in keys.iter().enumerate() {
                        map.insert(
                            (*key).to_string(),
                            QmlValue::Number(args.get(i).and_then(QmlValue::as_f64).unwrap_or(0.0)),
                        );
                    }
                }
                "vector4d" => {
                    let keys = ["x", "y", "z", "w"];
                    for (i, key) in keys.iter().enumerate() {
                        map.insert(
                            (*key).to_string(),
                            QmlValue::Number(args.get(i).and_then(QmlValue::as_f64).unwrap_or(0.0)),
                        );
                    }
                }
                _ => {
                    map.insert(
                        "values".into(),
                        QmlValue::Array(args.to_vec()),
                    );
                }
            }
            Ok(QmlValue::Map(map))
        });
    }
    engine.register_native_method(qt, "locale", |_engine, _object, _args| {
        let mut map = BTreeMap::new();
        map.insert("name".into(), QmlValue::String("es_MX".into()));
        Ok(QmlValue::Map(map))
    });
    engine.register_native_method(qt, "formatTime", |_engine, _object, _args| {
        Ok(QmlValue::String("00:00".into()))
    });
    qt
}

fn qt_constants() -> Vec<(String, QmlValue)> {
    let mut map = BTreeMap::new();
    let mut add = |name: &str, value: f64| {
        map.insert(name.to_string(), QmlValue::Number(value));
    };
    add("ArrowCursor", 0.0);
    add("UpArrowCursor", 1.0);
    add("CrossCursor", 2.0);
    add("WaitCursor", 3.0);
    add("IBeamCursor", 4.0);
    add("SizeVerCursor", 5.0);
    add("SizeHorCursor", 6.0);
    add("SizeBDiagCursor", 7.0);
    add("SizeFDiagCursor", 8.0);
    add("SizeAllCursor", 9.0);
    add("BlankCursor", 10.0);
    add("SplitV", 11.0);
    add("SplitH", 12.0);
    add("PointingHandCursor", 13.0);
    add("ForbiddenCursor", 14.0);
    add("WhatsThisCursor", 15.0);
    add("BusyCursor", 16.0);
    add("OpenHandCursor", 17.0);
    add("ClosedHandCursor", 18.0);
    add("NoButton", 0.0);
    add("LeftButton", 1.0);
    add("RightButton", 2.0);
    add("MiddleButton", 4.0);
    add("BackButton", 8.0);
    add("ForwardButton", 16.0);
    add("AllButtons", 31.0);
    add("ShiftModifier", 0x02000000 as f64);
    add("ControlModifier", 0x04000000 as f64);
    add("AltModifier", 0x08000000 as f64);
    add("MetaModifier", 0x10000000 as f64);
    add("NoModifier", 0.0);
    add("Key_0", 48.0);
    add("Key_1", 49.0);
    add("Key_2", 50.0);
    add("Key_3", 51.0);
    add("Key_4", 52.0);
    add("Key_5", 53.0);
    add("Key_6", 54.0);
    add("Key_7", 55.0);
    add("Key_8", 56.0);
    add("Key_9", 57.0);
    add("Key_Space", 32.0);
    add("Key_Escape", 16777216.0);
    add("Key_Return", 16777220.0);
    add("Key_Enter", 16777221.0);
    add("Key_Home", 16777223.0);
    add("Key_End", 16777224.0);
    add("Key_Left", 16777234.0);
    add("Key_Up", 16777235.0);
    add("Key_Right", 16777236.0);
    add("Key_Down", 16777237.0);
    add("Key_Backspace", 16777219.0);
    add("Key_Delete", 16777223.0);
    add("Key_Tab", 16777217.0);
    add("AlignLeft", 1.0);
    add("AlignRight", 2.0);
    add("AlignHCenter", 4.0);
    add("AlignJustify", 8.0);
    add("AlignTop", 32.0);
    add("AlignBottom", 64.0);
    add("AlignVCenter", 128.0);
    add("AlignCenter", 132.0);
    add("AlignAbsolute", 16.0);
    add("LeftToRight", 0.0);
    add("RightToLeft", 1.0);
    add("ImhNone", 0.0);
    add("ImhNoPredictiveText", 1.0);
    add("ImhSensitiveData", 2.0);
    add("ImhUrlCharactersOnly", 4.0);
    add("ImhFormattedNumbersOnly", 8.0);
    add("ImhHiddenText", 16.0);
    add("ImhNoAutoUppercase", 32.0);
    add("ImhPreferNumbers", 64.0);
    add("ImhPreferLowercase", 128.0);
    add("ImhPreferUppercase", 256.0);
    add("ImhMultiLine", 512.0);
    add("ImhDigitsOnly", 1024.0);
    add("ImhPreferLatin", 2048.0);
    add("ImhUppercaseOnly", 4096.0);
    add("ImhLowercaseOnly", 8192.0);
    map.into_iter().map(|(k, v)| (k, v)).collect()
}

fn format_rgba(r: f64, g: f64, b: f64, a: f64) -> String {
    format!(
        "rgba({}, {}, {}, {})",
        (r.clamp(0.0, 1.0) * 255.0).round() as u32,
        (g.clamp(0.0, 1.0) * 255.0).round() as u32,
        (b.clamp(0.0, 1.0) * 255.0).round() as u32,
        a.clamp(0.0, 1.0)
    )
}

/// Local color parser for `Qt.alpha`/`darker`/`lighter`, matching the
/// subset of color strings accepted by `kani-render::Color::parse`.
fn parse_color(color: &str) -> (f64, f64, f64, f64) {
    let value = color.trim().to_ascii_lowercase();
    if let Some(hsl) = parse_functional_color(&value) {
        return hsl;
    }
    let hex = value.strip_prefix('#').unwrap_or("");
    let pair = |s: &str| u8::from_str_radix(s, 16).ok().map(f64::from);
    let from_hex = match hex.len() {
        3 => Some((
            pair(&hex[0..1]).unwrap_or(0.0) * 17.0,
            pair(&hex[1..2]).unwrap_or(0.0) * 17.0,
            pair(&hex[2..3]).unwrap_or(0.0) * 17.0,
            1.0,
        )),
        4 => Some((
            pair(&hex[1..2]).unwrap_or(0.0) * 17.0,
            pair(&hex[2..3]).unwrap_or(0.0) * 17.0,
            pair(&hex[3..4]).unwrap_or(0.0) * 17.0,
            pair(&hex[0..1]).unwrap_or(255.0) / 255.0,
        )),
        6 => Some((
            pair(&hex[0..2]).unwrap_or(0.0),
            pair(&hex[2..4]).unwrap_or(0.0),
            pair(&hex[4..6]).unwrap_or(0.0),
            1.0,
        )),
        8 => Some((
            pair(&hex[2..4]).unwrap_or(0.0),
            pair(&hex[4..6]).unwrap_or(0.0),
            pair(&hex[6..8]).unwrap_or(0.0),
            pair(&hex[0..2]).unwrap_or(255.0) / 255.0,
        )),
        _ => None,
    };
    if let Some(value) = from_hex {
        return value;
    }
    match value.as_str() {
        "transparent" => (0.0, 0.0, 0.0, 0.0),
        "black" => (0.0, 0.0, 0.0, 1.0),
        "white" => (255.0, 255.0, 255.0, 1.0),
        "red" => (255.0, 0.0, 0.0, 1.0),
        "green" => (0.0, 128.0, 0.0, 1.0),
        "blue" => (0.0, 0.0, 255.0, 1.0),
        "yellow" => (255.0, 255.0, 0.0, 1.0),
        "cyan" | "aqua" => (0.0, 255.0, 255.0, 1.0),
        "magenta" | "fuchsia" => (255.0, 0.0, 255.0, 1.0),
        "gray" | "grey" => (128.0, 128.0, 128.0, 1.0),
        _ => (0.0, 0.0, 0.0, 1.0),
    }
}

fn parse_functional_color(value: &str) -> Option<(f64, f64, f64, f64)> {
    let open = value.find('(')?;
    if !value.ends_with(')') {
        return None;
    }
    let name = value[..open].trim();
    let inner = &value[open + 1..value.len() - 1];
    let tokens: Vec<&str> = inner
        .split(|c: char| c == ',' || c == '/' || c.is_whitespace())
        .filter(|token| !token.is_empty())
        .collect();
    let parse_f = |token: &str| token.trim().parse::<f64>().ok();
    match name {
        "rgb" | "rgba" if tokens.len() == 3 || tokens.len() == 4 => {
            let channel = |token: &str| {
                let token = token.trim();
                let value = if let Some(percent) = token.strip_suffix('%') {
                    parse_f(percent)? / 100.0 * 255.0
                } else {
                    parse_f(token)?
                };
                Some(value.clamp(0.0, 255.0))
            };
            let r = channel(tokens[0])?;
            let g = channel(tokens[1])?;
            let b = channel(tokens[2])?;
            let a = if tokens.len() == 4 {
                let token = tokens[3].trim();
                let value = if let Some(percent) = token.strip_suffix('%') {
                    parse_f(percent)? / 100.0
                } else {
                    let value = parse_f(token)?;
                    if value > 1.0 { value / 255.0 } else { value }
                };
                value.clamp(0.0, 1.0)
            } else {
                1.0
            };
            Some((r, g, b, a))
        }
        "hsl" | "hsla" if tokens.len() == 3 || tokens.len() == 4 => {
            let hue_token = tokens[0].trim();
            let degrees = if let Some(v) = hue_token.strip_suffix("deg") {
                parse_f(v)?
            } else if let Some(v) = hue_token.strip_suffix("turn") {
                parse_f(v)? * 360.0
            } else if let Some(v) = hue_token.strip_suffix("rad") {
                parse_f(v)? * 180.0 / std::f64::consts::PI
            } else {
                parse_f(hue_token)?
            };
            let unit = |token: &str| {
                let token = token.trim();
                let value = if let Some(percent) = token.strip_suffix('%') {
                    parse_f(percent)? / 100.0
                } else {
                    let value = parse_f(token)?;
                    if value > 1.0 { value / 100.0 } else { value }
                };
                Some(value.clamp(0.0, 1.0))
            };
            let s = unit(tokens[1])?;
            let l = unit(tokens[2])?;
            let a = if tokens.len() == 4 {
                let token = tokens[3].trim();
                let value = if let Some(percent) = token.strip_suffix('%') {
                    parse_f(percent)? / 100.0
                } else {
                    let value = parse_f(token)?;
                    if value > 1.0 { value / 255.0 } else { value }
                };
                value.clamp(0.0, 1.0)
            } else {
                1.0
            };
            let (r, g, b) = hsl_to_rgb_degrees(degrees, s, l);
            Some((r * 255.0, g * 255.0, b * 255.0, a))
        }
        _ => None,
    }
}

fn with_alpha(color: &str, alpha: f64) -> String {
    let (r, g, b, _) = parse_color(color);
    format!(
        "#{:02x}{:02x}{:02x}{:02x}",
        (alpha.clamp(0.0, 1.0) * 255.0).round() as u8,
        r.round() as u8,
        g.round() as u8,
        b.round() as u8
    )
}

fn scale_color(color: &str, factor: f64) -> String {
    let (r, g, b, a) = parse_color(color);
    let channel = |value: f64| (value * factor).clamp(0.0, 255.0).round() as u8;
    format!(
        "#{:02x}{:02x}{:02x}{:02x}",
        (a * 255.0).round() as u8,
        channel(r),
        channel(g),
        channel(b)
    )
}

/// Qt's `Qt.hsla()` takes hue, saturation and lightness in `0.0..=1.0`.
fn hsl_to_rgb(h: f64, s: f64, l: f64) -> (f64, f64, f64) {
    let s = s.clamp(0.0, 1.0);
    let l = l.clamp(0.0, 1.0);
    let h = if h.is_finite() { h - h.floor() } else { 0.0 };
    hsl_to_rgb_unit(h, s, l)
}

fn hsl_to_rgb_degrees(degrees: f64, s: f64, l: f64) -> (f64, f64, f64) {
    let h = ((degrees % 360.0) + 360.0) % 360.0 / 360.0;
    hsl_to_rgb_unit(h, s, l)
}

fn hsl_to_rgb_unit(h: f64, s: f64, l: f64) -> (f64, f64, f64) {
    let c = (1.0 - (2.0 * l - 1.0).abs()) * s;
    let x = c * (1.0 - ((h * 6.0) % 2.0 - 1.0).abs());
    let m = l - c / 2.0;
    let (r, g, b) = match ((h * 6.0) as i64).rem_euclid(6) {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    (r + m, g + m, b + m)
}
