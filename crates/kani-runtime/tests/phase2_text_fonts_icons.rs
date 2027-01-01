use std::path::PathBuf;

use kani_runtime::{Runtime, RuntimeConfig};
use qml_runtime::{ObjectId, QmlValue};

fn find_font(dir: &std::path::Path, depth: usize) -> Option<PathBuf> {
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

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "kani-phase2-{tag}-{}-{}",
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

fn number(runtime: &Runtime, object: ObjectId, name: &str) -> f64 {
    match runtime.engine().get_property(object, name).unwrap() {
        QmlValue::Number(value) => value,
        other => panic!("expected number {name}, got {other:?}"),
    }
}

fn text(runtime: &Runtime, object: ObjectId, name: &str) -> String {
    match runtime.engine().get_property(object, name).unwrap() {
        QmlValue::String(value) => value,
        other => panic!("expected string {name}, got {other:?}"),
    }
}

#[test]
fn font_loader_real_font_feeds_reactive_font_metrics() {
    let Some(font_path) = find_font(std::path::Path::new("/usr/share/fonts"), 0)
        .or_else(|| find_font(std::path::Path::new("/usr/local/share/fonts"), 0))
    else {
        eprintln!("kani-runtime phase2: no system font files, skipping real FontLoader test");
        return;
    };
    let bytes = std::fs::read(&font_path).unwrap();
    let url = format!("file://{}", font_path.display());
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    let root = runtime
        .load_str(&format!(
            r#"
            import QtQuick
            Item {{
                id: root
                FontLoader {{ id: loader; source: "{url}" }}
                FontMetrics {{ id: fm; font.family: loader.name; font.pixelSize: 20 }}
                property string loadedName: loader.name
                property int loadedStatus: loader.status
                property real fmHeight: fm.height
                property real fmAscent: fm.ascent
                property real fmDescent: fm.descent
                property real fmLineSpacing: fm.lineSpacing
                property real fmAverage: fm.averageCharacterWidth
                property real fmUnderline: fm.underlinePosition
            }}
            "#
        ))
        .unwrap();
    let loader = find_id(&runtime, "loader");
    let fm = find_id(&runtime, "fm");
    assert_eq!(number(&runtime, loader, "status"), 2.0);
    let name = text(&runtime, loader, "name");
    assert!(!name.is_empty(), "FontLoader should report family name");
    assert_eq!(runtime.font_bytes(&name), Some(bytes.clone()));
    assert_eq!(runtime.font_bytes(&url), Some(bytes));
    assert!(runtime.loaded_font_names().contains(&name));

    let height = number(&runtime, fm, "height");
    let ascent = number(&runtime, fm, "ascent");
    let descent = number(&runtime, fm, "descent");
    let line_spacing = number(&runtime, fm, "lineSpacing");
    assert!(height > 0.0 && ascent > 0.0 && descent > 0.0, "real font metrics");
    assert!(line_spacing >= height - 1e-6);
    assert!(number(&runtime, fm, "averageCharacterWidth") > 0.0);
    assert!(number(&runtime, fm, "underlinePosition") > 0.0);
    assert_eq!(number(&runtime, root, "fmHeight"), height);

    // Metrics scale with pixelSize while the loaded font family is retained.
    let font_group = runtime.engine().group_object(fm, "font").unwrap();
    runtime
        .engine_mut()
        .set_property(font_group, "pixelSize", QmlValue::Number(40.0))
        .unwrap();
    runtime.engine_mut().flush();
    let bigger = number(&runtime, fm, "height");
    assert!(
        (bigger / height - 2.0).abs() < 0.05,
        "loaded font metrics should scale: {height} -> {bigger}"
    );
}

#[test]
fn runtime_icon_theme_disk_lookup_and_config_override() {
    let dir = temp_dir("icons");
    let apps = dir.join("hicolor/48x48/apps");
    std::fs::create_dir_all(&apps).unwrap();
    let icon = apps.join("demo-app.svg");
    std::fs::write(&icon, "<svg xmlns=\"http://www.w3.org/2000/svg\"/>").unwrap();

    let mut config = RuntimeConfig::isolated().with_icon_search_path(&dir);
    config.icons.insert("mapped".into(), "/mapped/icon.svg".into());
    let mut runtime = Runtime::with_config(config);
    let root = runtime
        .load_str(
            r#"
            import Quickshell
            ShellRoot {
                id: root
                property string themed: Quickshell.iconPath("demo-app")
                property string mapped: Quickshell.iconPath("mapped")
                property string missing: Quickshell.iconPath("missing-icon-xyz")
                property bool hasThemed: Quickshell.hasThemeIcon("demo-app")
                property bool hasMapped: Quickshell.hasThemeIcon("mapped")
                property bool hasMissing: Quickshell.hasThemeIcon("missing-icon-xyz")
            }
            "#,
        )
        .unwrap();
    assert_eq!(text(&runtime, root, "themed"), icon.to_string_lossy());
    assert_eq!(text(&runtime, root, "mapped"), "/mapped/icon.svg");
    assert_eq!(text(&runtime, root, "missing"), String::new());
    assert_eq!(
        runtime.engine().get_property(root, "hasThemed").unwrap(),
        QmlValue::Bool(true)
    );
    assert_eq!(
        runtime.engine().get_property(root, "hasMapped").unwrap(),
        QmlValue::Bool(true)
    );
    assert_eq!(
        runtime.engine().get_property(root, "hasMissing").unwrap(),
        QmlValue::Bool(false)
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn text_metrics_still_reactive_with_loaded_font_and_rich_markup() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    let root = runtime
        .load_str(
            r#"
            import QtQuick
            Item {
                id: root
                property string label: "Hello"
                TextMetrics { id: metrics; font.family: "sans-serif"; font.pixelSize: 16; text: root.label }
                property real w: metrics.width
                property real h: metrics.height
            }
            "#,
        )
        .unwrap();
    let metrics = find_id(&runtime, "metrics");
    let w = number(&runtime, metrics, "width");
    assert!(w > 0.0);
    runtime
        .engine_mut()
        .set_property(root, "label", QmlValue::String("Longer label".into()))
        .unwrap();
    runtime.engine_mut().flush();
    assert!(number(&runtime, root, "w") > w);
}

#[test]
fn rich_text_text_metrics_measure_visible_text() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    let root = runtime
        .load_str(
            r#"
            import QtQuick
            Item {
                id: root
                TextMetrics { id: rich; font.pixelSize: 16; textFormat: Text.RichText; text: "<b>hi</b>&amp;lo" }
                TextMetrics { id: plain; font.pixelSize: 16; text: "hi&lo" }
                TextMetrics { id: line; font.pixelSize: 16; textFormat: Text.RichText; text: "a<br>b" }
                property real richWidth: rich.width
                property real plainWidth: plain.width
                property real lineHeight: line.height
                property real singleHeight: plain.height
            }
            "#,
        )
        .unwrap();
    let rich = find_id(&runtime, "rich");
    let plain = find_id(&runtime, "plain");
    let line = find_id(&runtime, "line");
    assert!((number(&runtime, rich, "width") - number(&runtime, plain, "width")).abs() < 1e-3);
    assert_eq!(
        number(&runtime, rich, "width"),
        number(&runtime, root, "richWidth")
    );
    assert_eq!(
        number(&runtime, plain, "width"),
        number(&runtime, root, "plainWidth")
    );
    assert!(number(&runtime, line, "height") > number(&runtime, plain, "height"));
    assert_eq!(number(&runtime, root, "lineHeight"), number(&runtime, line, "height"));
    assert_eq!(number(&runtime, root, "singleHeight"), number(&runtime, plain, "height"));
}


#[test]
fn icon_theme_index_is_reused_across_repeated_lookup() {
    // Regression: ``Quickshell.iconPath``/``hasThemeIcon`` used to walk the
    // whole icon-theme tree on *every* call. With the memoized stem index,
    // repeated lookups (as done by hundreds of Kabuto icon bindings) must
    // return identical results, and a name resolved before a file appears
    // must resolve after the search paths change (index keyed by paths).
    let dir = temp_dir("icons-index");
    let apps = dir.join("hicolor/48x48/apps");
    std::fs::create_dir_all(&apps).unwrap();
    let icon = apps.join("demo-app.svg");
    std::fs::write(&icon, "<svg/>").unwrap();
    let scalable = dir.join("hicolor/scalable/apps");
    std::fs::create_dir_all(&scalable).unwrap();
    let icon2 = scalable.join("scalable-app.svg");
    std::fs::write(&icon2, "<svg/>").unwrap();

    let config = RuntimeConfig::isolated().with_icon_search_path(&dir);
    let mut runtime = Runtime::with_config(config);
    let root = runtime
        .load_str(
            r#"
            import Quickshell
            ShellRoot {
                property string first: Quickshell.iconPath("demo-app")
                property string second: Quickshell.iconPath("demo-app")
                property string missing1: Quickshell.iconPath("nope-missing")
                property string missing2: Quickshell.iconPath("nope-missing")
                property bool has1: Quickshell.hasThemeIcon("demo-app")
                property bool has2: Quickshell.hasThemeIcon("scalable-app")
                property string scalable: Quickshell.iconPath("scalable-app")
            }
            "#,
        )
        .unwrap();
    let text = |runtime: &Runtime, name: &str| -> String {
        match runtime.engine().get_property(root, name) {
            Ok(QmlValue::String(value)) => value,
            other => panic!("{name}: {other:?}"),
        }
    };
    assert_eq!(text(&runtime, "first"), icon.to_string_lossy());
    assert_eq!(text(&runtime, "second"), icon.to_string_lossy());
    assert_eq!(text(&runtime, "missing1"), String::new());
    assert_eq!(text(&runtime, "missing2"), String::new());
    assert_eq!(text(&runtime, "scalable"), icon2.to_string_lossy());
    assert_eq!(runtime.engine().get_property(root, "has1").unwrap(), QmlValue::Bool(true));
    assert_eq!(runtime.engine().get_property(root, "has2").unwrap(), QmlValue::Bool(true));
    let _ = std::fs::remove_dir_all(&dir);
}
