use std::collections::BTreeMap;
use std::path::PathBuf;

use kani_runtime::{Runtime, RuntimeConfig};
use qml_runtime::{ObjectId, QmlValue};

fn find_id(runtime: &Runtime, id_name: &str) -> ObjectId {
    runtime
        .engine()
        .object_ids()
        .into_iter()
        .find(|id| {
            runtime
                .engine()
                .object(*id)
                .and_then(|object| object.id_name.as_deref())
                == Some(id_name)
        })
        .unwrap_or_else(|| panic!("id {id_name} not found"))
}

fn property_number(runtime: &Runtime, object: ObjectId, name: &str) -> f64 {
    match runtime.engine().get_property(object, name).unwrap() {
        QmlValue::Number(value) => value,
        other => panic!("expected number {name}, got {other:?}"),
    }
}

fn property_string(runtime: &Runtime, object: ObjectId, name: &str) -> String {
    match runtime.engine().get_property(object, name).unwrap() {
        QmlValue::String(value) => value,
        other => panic!("expected string {name}, got {other:?}"),
    }
}

fn property_bool(runtime: &Runtime, object: ObjectId, name: &str) -> bool {
    match runtime.engine().get_property(object, name).unwrap() {
        QmlValue::Bool(value) => value,
        other => panic!("expected bool {name}, got {other:?}"),
    }
}

fn property_map(runtime: &Runtime, object: ObjectId, name: &str) -> BTreeMap<String, QmlValue> {
    match runtime.engine().get_property(object, name).unwrap() {
        QmlValue::Map(map) => map,
        other => panic!("expected map {name}, got {other:?}"),
    }
}

fn assert_rect(map: &BTreeMap<String, QmlValue>) {
    for key in ["x", "y", "width", "height"] {
        let value = map
            .get(key)
            .and_then(QmlValue::as_f64)
            .unwrap_or_else(|| panic!("rect missing numeric {key}: {map:?}"));
        assert!(value.is_finite(), "{key} not finite: {map:?}");
    }
    assert!(map["width"].as_f64().unwrap() > 0.0, "{map:?}");
    assert!(map["height"].as_f64().unwrap() > 0.0, "{map:?}");
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "kani-phase1b-{tag}-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn text_metrics_are_computed_and_reactive() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    let root = runtime
        .load_str(
            r#"
            import QtQuick
            Item {
                id: root
                property string label: "Hello"
                TextMetrics {
                    id: metrics
                    font.family: "sans-serif"
                    font.pixelSize: 16
                    font.weight: Font.Medium
                    text: root.label
                }
                TextMetrics {
                    id: eliding
                    font.family: "sans-serif"
                    font.pixelSize: 12
                    text: "A very long label that must be elided"
                    elide: Text.ElideRight
                    elideWidth: 60
                }
                property real initialWidth: metrics.width
                property real initialHeight: metrics.height
                property real initialAdvance: metrics.advanceWidth
                property real initialAdvanceHeight: metrics.advanceHeight
                property var rect: metrics.boundingRect
                property var tight: metrics.tightBoundingRect
                property string elided: eliding.elidedText
                property bool truncated: eliding.truncated
            }
            "#,
        )
        .unwrap();
    let metrics = find_id(&runtime, "metrics");
    let eliding = find_id(&runtime, "eliding");

    let width = property_number(&runtime, metrics, "width");
    let height = property_number(&runtime, metrics, "height");
    let advance_width = property_number(&runtime, metrics, "advanceWidth");
    let advance_height = property_number(&runtime, metrics, "advanceHeight");
    assert!(width > 0.0);
    assert!(height > 0.0);
    assert!(advance_width > 0.0);
    assert!(advance_height > 0.0);
    assert_eq!(property_number(&runtime, root, "initialWidth"), width);
    assert_eq!(property_number(&runtime, root, "initialHeight"), height);
    assert!(property_number(&runtime, root, "initialAdvance") > 0.0);
    assert!(property_number(&runtime, root, "initialAdvanceHeight") > 0.0);

    let rect = property_map(&runtime, root, "rect");
    assert_rect(&rect);
    let tight = property_map(&runtime, root, "tight");
    assert_rect(&tight);

    let elided = property_string(&runtime, root, "elided");
    assert!(
        elided != "A very long label that must be elided",
        "long text should be elided"
    );
    assert!(elided.contains('…'), "unexpected elided text: {elided}");
    assert!(property_bool(&runtime, root, "truncated"));

    // Text changes propagate through QML bindings to metrics.
    runtime
        .engine_mut()
        .set_property(root, "label", QmlValue::String("A considerably longer label".into()))
        .unwrap();
    runtime.engine_mut().flush();
    let wider = property_number(&runtime, metrics, "width");
    assert!(wider > width, "expected width to grow: {width} -> {wider}");
    assert_eq!(property_number(&runtime, root, "initialWidth"), wider);

    // Multi-line text increases height.
    runtime
        .engine_mut()
        .set_property(
            metrics,
            "text",
            QmlValue::String("first line\nsecond line\nthird line".into()),
        )
        .unwrap();
    runtime.engine_mut().flush();
    let multiline_height = property_number(&runtime, metrics, "height");
    assert!(
        multiline_height > height,
        "expected multiline height to grow: {height} -> {multiline_height}"
    );

    // Font changes propagate reactively as well.
    let before_font_height = property_number(&runtime, metrics, "height");
    let before_font_width = property_number(&runtime, metrics, "width");
    let font_group = runtime
        .engine()
        .group_object(metrics, "font")
        .expect("metrics should have a font group");
    runtime
        .engine_mut()
        .set_property(font_group, "pixelSize", QmlValue::Number(32.0))
        .unwrap();
    runtime.engine_mut().flush();
    assert!(
        property_number(&runtime, metrics, "height") > before_font_height,
        "pixelSize change should increase height"
    );
    assert!(
        property_number(&runtime, metrics, "width") > before_font_width,
        "pixelSize change should increase width"
    );

    // Elided text and truncated state react to elideWidth.
    runtime
        .engine_mut()
        .set_property(eliding, "elideWidth", QmlValue::Number(200.0))
        .unwrap();
    runtime.engine_mut().flush();
    let wider_elided = property_string(&runtime, eliding, "elidedText");
    assert!(wider_elided.len() >= elided.len());
}

#[test]
fn font_metrics_compute_values_and_update_with_font() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    let root = runtime
        .load_str(
            r#"
            import QtQuick
            Item {
                id: root
                FontMetrics {
                    id: fm
                    font.family: "sans-serif"
                    font.pixelSize: 20
                    font.weight: Font.Bold
                }
                FontMetrics {
                    id: mono
                    font.family: "Pixel Operator Mono"
                    font.pixelSize: 20
                }
                property real fmHeight: fm.height
                property real fmAscent: fm.ascent
                property real fmDescent: fm.descent
                property real fmLeading: fm.leading
                property real fmAverage: fm.averageCharacterWidth
                property real fmLineSpacing: fm.lineSpacing
                property real fmUnderline: fm.underlinePosition
                property real fmOverline: fm.overlinePosition
                property real fmStrike: fm.strikeOutPosition
                property real fmLineWidth: fm.lineWidth
                property real monoWidth: mono.averageCharacterWidth
                function advance(text) { return fm.advanceWidth(text); }
                function horizontal(text) { return fm.horizontalAdvance(text); }
                function bounds(text) { return fm.boundingRect(text); }
                function tightBounds(text) { return fm.tightBoundingRect(text); }
                function elided(text, width) {
                    return fm.elidedText(text, Text.ElideRight, width);
                }
            }
            "#,
        )
        .unwrap();
    let fm = find_id(&runtime, "fm");
    let mono = find_id(&runtime, "mono");

    let height = property_number(&runtime, fm, "height");
    let ascent = property_number(&runtime, fm, "ascent");
    let descent = property_number(&runtime, fm, "descent");
    let leading = property_number(&runtime, fm, "leading");
    let average = property_number(&runtime, fm, "averageCharacterWidth");
    let line_spacing = property_number(&runtime, fm, "lineSpacing");
    let underline = property_number(&runtime, fm, "underlinePosition");
    let overline = property_number(&runtime, fm, "overlinePosition");
    let strike = property_number(&runtime, fm, "strikeOutPosition");
    let line_width = property_number(&runtime, fm, "lineWidth");

    assert!(height > 0.0);
    assert!(ascent > 0.0);
    assert!(descent > 0.0);
    assert!(leading >= 0.0);
    assert!(average > 0.0);
    assert!(line_spacing >= height);
    assert!(underline > 0.0);
    assert!(overline > 0.0);
    assert!(strike > 0.0);
    assert!(line_width > 0.0);
    assert!(property_number(&runtime, mono, "averageCharacterWidth") > 0.0);
    assert_ne!(property_number(&runtime, root, "monoWidth"), 0.0);

    assert_eq!(property_number(&runtime, root, "fmHeight"), height);
    assert_eq!(property_number(&runtime, root, "fmAscent"), ascent);
    assert_eq!(property_number(&runtime, root, "fmDescent"), descent);
    assert_eq!(property_number(&runtime, root, "fmLeading"), leading);
    assert_eq!(property_number(&runtime, root, "fmAverage"), average);
    assert_eq!(property_number(&runtime, root, "fmLineSpacing"), line_spacing);
    assert_eq!(property_number(&runtime, root, "fmUnderline"), underline);
    assert_eq!(property_number(&runtime, root, "fmOverline"), overline);
    assert_eq!(property_number(&runtime, root, "fmStrike"), strike);
    assert_eq!(property_number(&runtime, root, "fmLineWidth"), line_width);

    let advance = runtime
        .engine_mut()
        .invoke(root, "advance", vec![QmlValue::String("hello".into())])
        .unwrap();
    let advance = advance.as_f64().unwrap();
    assert!(advance > 0.0);
    let horizontal = runtime
        .engine_mut()
        .invoke(root, "horizontal", vec![QmlValue::String("hello".into())])
        .unwrap()
        .as_f64()
        .unwrap();
    assert_eq!(horizontal, advance);

    for method in ["bounds", "tightBounds"] {
        let map = runtime
            .engine_mut()
            .invoke(root, method, vec![QmlValue::String("hello".into())])
            .unwrap();
        let QmlValue::Map(map) = map else {
            panic!("expected rect map from {method}");
        };
        assert_rect(&map);
    }
    let elided = runtime
        .engine_mut()
        .invoke(
            root,
            "elided",
            vec![
                QmlValue::String("hello world from kani".into()),
                QmlValue::Number(40.0),
            ],
        )
        .unwrap();
    let QmlValue::String(elided) = elided else {
        panic!("expected string from elided");
    };
    assert!(elided.contains('…'));

    let before = property_number(&runtime, fm, "height");
    let font_group = runtime.engine().group_object(fm, "font").unwrap();
    runtime
        .engine_mut()
        .set_property(font_group, "pixelSize", QmlValue::Number(40.0))
        .unwrap();
    runtime.engine_mut().flush();
    assert!(
        property_number(&runtime, fm, "height") > before,
        "FontMetrics should react to font.pixelSize"
    );
    assert_eq!(
        property_number(&runtime, root, "fmHeight"),
        property_number(&runtime, fm, "height")
    );
}

#[test]
fn font_loader_loads_local_fonts_and_reports_errors() {
    let dir = temp_dir("fonts");
    let font_path = dir.join("TestFont.ttf");
    let font_bytes = vec![
        0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    std::fs::write(&font_path, &font_bytes).unwrap();
    let font_url = format!("file://{}", font_path.display());
    let missing_url = format!("file://{}", dir.join("MissingFont.ttf").display());

    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    let root = runtime
        .load_str(&format!(
            r#"
            import QtQuick
            Item {{
                id: root
                FontLoader {{
                    id: valid
                    source: "{font_url}"
                }}
                FontLoader {{
                    id: missing
                    source: "{missing_url}"
                }}
                property int validStatus: valid.status
                property string validName: valid.name
                property int missingStatus: missing.status
                property int readyEnum: FontLoader.Ready
                property int errorEnum: FontLoader.Error
                property int nullEnum: FontLoader.Null
            }}
            "#
        ))
        .unwrap();
    let valid = find_id(&runtime, "valid");
    let missing = find_id(&runtime, "missing");

    assert_eq!(property_number(&runtime, root, "readyEnum"), 2.0);
    assert_eq!(property_number(&runtime, root, "errorEnum"), 3.0);
    assert_eq!(property_number(&runtime, root, "nullEnum"), 0.0);
    assert_eq!(property_number(&runtime, valid, "status"), 2.0);
    assert_eq!(property_number(&runtime, root, "validStatus"), 2.0);
    let name = property_string(&runtime, valid, "name");
    assert!(!name.is_empty());
    assert_eq!(property_string(&runtime, root, "validName"), name);
    assert_eq!(name, "TestFont");
    assert_eq!(runtime.font_bytes("TestFont"), Some(font_bytes.clone()));
    assert!(runtime.loaded_font_names().contains(&"TestFont".to_string()));
    assert!(runtime
        .loaded_fonts()
        .iter()
        .any(|(_, bytes)| bytes == &font_bytes));

    assert_eq!(property_number(&runtime, missing, "status"), 3.0);
    assert_eq!(property_number(&runtime, root, "missingStatus"), 3.0);
    assert!(property_string(&runtime, missing, "name").is_empty());

    // Changing a FontLoader source updates status and name reactively.
    runtime
        .engine_mut()
        .set_property(missing, "source", QmlValue::String(font_url))
        .unwrap();
    runtime.engine_mut().flush();
    assert_eq!(property_number(&runtime, missing, "status"), 2.0);
    assert_eq!(property_string(&runtime, missing, "name"), "TestFont");

    // Empty source returns to Null.
    runtime
        .engine_mut()
        .set_property(valid, "source", QmlValue::String(String::new()))
        .unwrap();
    runtime.engine_mut().flush();
    assert_eq!(property_number(&runtime, valid, "status"), 0.0);
    assert!(property_string(&runtime, valid, "name").is_empty());

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn int_validator_validates_and_integrates_with_text_input() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    let root = runtime
        .load_str(
            r#"
            import QtQuick
            Item {
                id: root
                property int minimum: 1
                property int maximum: 10
                IntValidator {
                    id: intValidator
                    bottom: root.minimum
                    top: root.maximum
                }
                TextInput {
                    id: field
                    text: "5"
                    validator: intValidator
                }
                property int acceptable5: intValidator.validate("5")
                property int acceptable10: intValidator.validate("10")
                property int intermediateEmpty: intValidator.validate("")
                property int invalidText: intValidator.validate("abc")
                property int invalidOutOfRange: (intValidator.bottom === intValidator.bottom && intValidator.top === intValidator.top) ? intValidator.validate("99") : -1
                property bool fieldInitial: field.acceptableInput
                property int acceptableEnum: IntValidator.Acceptable
                property int intermediateEnum: IntValidator.Intermediate
                property int invalidEnum: IntValidator.Invalid
                function validate(value) { return intValidator.validate(value); }
                function partial(value) { return intValidator.hasPartial(value); }
            }
            "#,
        )
        .unwrap();
    let validator = find_id(&runtime, "intValidator");
    let field = find_id(&runtime, "field");

    assert_eq!(property_number(&runtime, root, "acceptableEnum"), 0.0);
    assert_eq!(property_number(&runtime, root, "intermediateEnum"), 1.0);
    assert_eq!(property_number(&runtime, root, "invalidEnum"), 2.0);
    assert_eq!(property_number(&runtime, validator, "bottom"), 1.0);
    assert_eq!(property_number(&runtime, validator, "top"), 10.0);
    // locale is a state property even when unset.
    assert!(runtime.engine().get_property(validator, "locale").is_ok());

    assert_eq!(property_number(&runtime, root, "acceptable5"), 0.0);
    assert_eq!(property_number(&runtime, root, "acceptable10"), 0.0);
    assert_eq!(property_number(&runtime, root, "intermediateEmpty"), 1.0);
    assert_eq!(property_number(&runtime, root, "invalidText"), 2.0);
    assert_eq!(property_number(&runtime, root, "invalidOutOfRange"), 2.0);

    let validate = |runtime: &mut Runtime, text: &str| -> f64 {
        runtime
            .engine_mut()
            .invoke(root, "validate", vec![QmlValue::String(text.into())])
            .unwrap()
            .as_f64()
            .unwrap()
    };
    assert_eq!(validate(&mut runtime, "1"), 0.0);
    assert_eq!(validate(&mut runtime, "7"), 0.0);
    assert_eq!(validate(&mut runtime, "0"), 2.0);
    assert_eq!(validate(&mut runtime, "-5"), 2.0);
    assert_eq!(validate(&mut runtime, "+"), 2.0);
    assert_eq!(validate(&mut runtime, "1.5"), 2.0);
    let partial = runtime
        .engine_mut()
        .invoke(root, "partial", vec![QmlValue::String(String::new())])
        .unwrap();
    assert_eq!(partial, QmlValue::Bool(true));

    assert!(property_bool(&runtime, root, "fieldInitial"));
    runtime
        .engine_mut()
        .set_property(field, "text", QmlValue::String("99".into()))
        .unwrap();
    runtime.engine_mut().flush();
    assert!(!property_bool(&runtime, field, "acceptableInput"));
    runtime
        .engine_mut()
        .set_property(field, "text", QmlValue::String("7".into()))
        .unwrap();
    runtime.engine_mut().flush();
    assert!(property_bool(&runtime, field, "acceptableInput"));

    // Changing the bound validator range updates acceptableInput reactively.
    runtime
        .engine_mut()
        .set_property(root, "maximum", QmlValue::Number(5.0))
        .unwrap();
    runtime.engine_mut().flush();
    assert!(!property_bool(&runtime, field, "acceptableInput"));
    assert_eq!(property_number(&runtime, validator, "top"), 5.0);
    assert_eq!(validate(&mut runtime, "5"), 0.0);
}

#[test]
fn qt_format_time_date_and_datetime() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    let root = runtime
        .load_str(
            r#"
            import QtQuick
            QtObject {
                id: root
                property string time24: Qt.formatTime(new Date(2024, 0, 2, 3, 4, 5), "hh:mm:ss")
                property string time12: Qt.formatTime(new Date(2024, 0, 2, 15, 4, 5), "hh:mm AP")
                property string time12short: Qt.formatTime(new Date(2024, 0, 2, 15, 4, 5), "h:m ap")
                property string dateStr: Qt.formatDate(new Date(2024, 0, 2, 15, 4, 5), "yyyy-MM-dd")
                property string dateTimeStr: Qt.formatDateTime(new Date(2024, 0, 2, 15, 4, 5), "yyyy-MM-dd hh:mm")
                property string fromNumber: Qt.formatTime(1704164645000, "hh:mm")
                property string fromString: Qt.formatTime("2024-01-02T03:04:05Z", "hh:mm")
                property string defaultTime: Qt.formatTime(new Date(2024, 0, 2, 3, 4, 5))
                function formatWith(value, pattern) { return Qt.formatTime(value, pattern); }
            }
            "#,
        )
        .unwrap();

    assert_eq!(property_string(&runtime, root, "time24"), "03:04:05");
    assert_eq!(property_string(&runtime, root, "time12"), "03:04 PM");
    assert_eq!(property_string(&runtime, root, "time12short"), "3:4 pm");
    assert_eq!(property_string(&runtime, root, "dateStr"), "2024-01-02");
    assert_eq!(property_string(&runtime, root, "dateTimeStr"), "2024-01-02 15:04");
    assert_eq!(property_string(&runtime, root, "fromNumber"), "03:04");
    assert_eq!(property_string(&runtime, root, "fromString"), "03:04");
    assert_eq!(property_string(&runtime, root, "defaultTime"), "03:04:05");

    let formatted = runtime
        .engine_mut()
        .invoke(
            root,
            "formatWith",
            vec![
                QmlValue::Number(1704164645000.0),
                QmlValue::String("hh:mm:ss".into()),
            ],
        )
        .unwrap();
    assert_eq!(formatted, QmlValue::String("03:04:05".into()));
    assert!(runtime.diagnostics().is_empty(), "{:?}", runtime.diagnostics());
}
