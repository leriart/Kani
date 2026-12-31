use std::path::{Path, PathBuf};

use qml_runtime::{Engine, QmlValue};

fn kani_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("crate lives inside the Kani workspace")
        .to_path_buf()
}

fn kabuto_root() -> PathBuf {
    std::env::var_os("QML_RUNTIME_KABUTO_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            kani_root()
                .parent()
                .map(|parent| parent.join("kabuto-shell"))
                .unwrap_or_else(|| PathBuf::from("/home/lerit/Documentos/GitHub/kabuto-shell"))
        })
}

#[test]
fn loads_real_kani_qml() {
    let good = kani_root().join("tests/fixtures/Good.qml");
    if good.is_file() {
        let mut engine = Engine::new();
        let root = engine.load_file(&good).unwrap();
        assert_eq!(engine.type_name(root), Some("Item"));
        assert!(engine.diagnostics().is_empty(), "{:?}", engine.diagnostics());
    }

    let animation = kani_root().join("tests/fixtures/animationframe.qml");
    if animation.is_file() {
        let mut engine = Engine::new_lenient();
        let root = engine.load_file(&animation).unwrap();
        assert_eq!(engine.type_name(root), Some("ShellRoot"));
        assert_eq!(engine.get_property(root, "frames").unwrap(), QmlValue::Number(0.0));
        engine.tick(100.0);
        let value = engine
            .get_property(root, "value")
            .unwrap()
            .as_f64()
            .unwrap();
        assert!(value > 0.0, "NumberAnimation on value should advance, got {value}");
    }
}

#[test]
fn loads_real_shell_layout_qml_leniently() {
    let path = kabuto_root().join("theme/ShellLayout.qml");
    if !path.is_file() {
        eprintln!("skipping: {} not found", path.display());
        return;
    }
    let mut engine = Engine::new_lenient();
    let root = engine.load_file(&path).unwrap();
    assert_eq!(engine.type_name(root), Some("Item"));
    assert_eq!(
        engine.get_property(root, "barPosition").unwrap(),
        QmlValue::String("top".to_string())
    );
    assert_eq!(
        engine.get_property(root, "effectiveBarPosition").unwrap(),
        QmlValue::String("top".to_string())
    );
    assert_eq!(
        engine.get_property(root, "effectiveBarWidth").unwrap(),
        QmlValue::Number(0.88)
    );

    // Reactive chain from the real document.
    engine.set_property(root, "barPosition", "bottom").unwrap();
    engine.flush();
    assert_eq!(
        engine.get_property(root, "effectiveBarPosition").unwrap(),
        QmlValue::String("bottom".to_string())
    );

    engine.set_property(root, "mareaActive", true).unwrap();
    engine.flush();
    assert_eq!(
        engine.get_property(root, "effectiveBarPosition").unwrap(),
        QmlValue::String("top".to_string())
    );
    assert_eq!(
        engine.get_property(root, "effectiveBarWidth").unwrap(),
        QmlValue::Number(1.0)
    );
    assert_eq!(
        engine.get_property(root, "effectiveDockPosition").unwrap(),
        QmlValue::String("bottom".to_string())
    );
    assert_eq!(
        engine.get_property(root, "effectiveBarAnchored").unwrap(),
        QmlValue::Bool(true)
    );

    // Dynamic dependencies: while mareaActive is true, the conditional does
    // not read barPosition.
    let deps = engine.dependencies_of(root, "effectiveBarPosition");
    assert_eq!(deps, vec![(root, "mareaActive".to_string())]);

    engine.set_property(root, "barPosition", "left").unwrap();
    engine.flush();
    assert_eq!(
        engine.get_property(root, "effectiveBarPosition").unwrap(),
        QmlValue::String("top".to_string())
    );

    engine.set_property(root, "mareaActive", false).unwrap();
    engine.flush();
    assert_eq!(
        engine.get_property(root, "effectiveBarPosition").unwrap(),
        QmlValue::String("left".to_string())
    );
    let deps = engine.dependencies_of(root, "effectiveBarPosition");
    assert_eq!(
        deps,
        vec![
            (root, "mareaActive".to_string()),
            (root, "barPosition".to_string())
        ]
    );

    // Real functions from ShellLayout work through the MiniJs subset.
    assert_eq!(
        engine
            .invoke(root, "validEdge", vec![QmlValue::String("left".to_string())])
            .unwrap(),
        QmlValue::Bool(true)
    );
    assert_eq!(
        engine
            .invoke(root, "validEdge", vec![QmlValue::String("middle".to_string())])
            .unwrap(),
        QmlValue::Bool(false)
    );
    assert_eq!(
        engine
            .invoke(
                root,
                "normalizeScreenName",
                vec![QmlValue::String("  HDMI-A-1  ".to_string())],
            )
            .unwrap(),
        QmlValue::String("hdmi-a-1".to_string())
    );

    // A Timer child (mareaApply/saveTimer) exists in the real document.
    assert!(engine.object_ids().iter().any(|id| {
        engine.type_name(*id) == Some("Timer")
            && engine
                .get_property(*id, "interval")
                .ok()
                .and_then(|value| value.as_f64())
                .is_some()
    }));
}

#[test]
fn loads_real_spectrum_feed_qml_leniently() {
    let path = kabuto_root().join("theme/SpectrumFeed.qml");
    if !path.is_file() {
        eprintln!("skipping: {} not found", path.display());
        return;
    }
    let mut engine = Engine::new_lenient();
    let root = engine.load_file(&path).unwrap();
    assert_eq!(engine.type_name(root), Some("Item"));
    assert_eq!(engine.get_property(root, "visible").unwrap(), QmlValue::Bool(false));
    assert_eq!(engine.get_property(root, "clients").unwrap(), QmlValue::Number(0.0));
    assert_eq!(engine.get_property(root, "retryDelay").unwrap(), QmlValue::Number(1000.0));
    assert_eq!(
        engine.get_property(root, "spec").unwrap(),
        QmlValue::Array(Vec::new())
    );

    // Bindings from the real file are registered even where the underlying
    // Quickshell service is outside the headless subset.
    let cache_home = engine.binding_info(root, "cacheHome").unwrap();
    assert!(cache_home.error.is_some());
    let data_dir = engine.binding_info(root, "dataDir").unwrap();
    assert!(data_dir
        .dependencies
        .iter()
        .any(|(object, name)| *object == root && name == "cacheHome"));
    assert_eq!(
        engine.get_property(root, "dataDir").unwrap(),
        QmlValue::String("/kabuto".to_string())
    );

    assert!(engine
        .object_ids()
        .iter()
        .any(|id| engine.type_name(*id) == Some("Connections")));
    assert!(engine
        .object_ids()
        .iter()
        .any(|id| engine.type_name(*id) == Some("Timer")));
    assert!(engine
        .diagnostics()
        .iter()
        .any(|diagnostic| diagnostic.message.contains("Quickshell")));
}
