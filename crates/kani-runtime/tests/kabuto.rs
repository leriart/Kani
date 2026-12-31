use std::path::{Path, PathBuf};

use kani_runtime::{
    Layer, Runtime, RuntimeConfig, Screen, WindowKind,
};
use qml_runtime::{ObjectId, QmlValue, Severity};

fn kabuto_root() -> Option<PathBuf> {
    let candidates = [
        std::env::var_os("QML_RUNTIME_KABUTO_ROOT").map(PathBuf::from),
        std::env::var_os("QML_SYNTAX_KABUTO_ROOT").map(PathBuf::from),
        Some(PathBuf::from(
            "/home/lerit/Documentos/GitHub/kabuto-shell",
        )),
    ];
    for candidate in candidates.into_iter().flatten() {
        if candidate.join("shell.qml").is_file() {
            return Some(candidate);
        }
    }
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf);
    if let Some(parent) = workspace.and_then(|path| path.parent().map(Path::to_path_buf)) {
        let sibling = parent.join("kabuto-shell");
        if sibling.join("shell.qml").is_file() {
            return Some(sibling);
        }
    }
    None
}

fn count_component(engine: &qml_runtime::Engine, name: &str) -> usize {
    engine
        .object_ids()
        .into_iter()
        .filter(|id| {
            engine
                .object(*id)
                .and_then(|object| object.component_name.as_deref())
                == Some(name)
        })
        .count()
}

fn find_object_by_type(engine: &qml_runtime::Engine, type_name: &str) -> Option<ObjectId> {
    engine
        .object_ids()
        .into_iter()
        .find(|id| engine.type_name(*id) == Some(type_name))
}

fn assert_no_unknown_quickshell_types(runtime: &Runtime) {
    for diagnostic in runtime.diagnostics() {
        assert!(
            !diagnostic.message.contains("unknown QML type"),
            "unknown type diagnostic: {}",
            diagnostic.message
        );
        assert_ne!(
            diagnostic.severity,
            Severity::Error,
            "error diagnostic: {}",
            diagnostic.message
        );
    }
}

#[test]
fn kabuto_theme_files_load_headless() {
    let Some(root) = kabuto_root() else {
        eprintln!("skipping: Kabuto root not found");
        return;
    };

    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    let shell_layout = root.join("theme/ShellLayout.qml");
    let layout_root = runtime.load_file(&shell_layout).unwrap();
    assert_eq!(runtime.engine().type_name(layout_root), Some("Item"));
    assert!(
        runtime.diagnostics().is_empty(),
        "{:?}",
        runtime.diagnostics()
    );
    assert_eq!(
        runtime.engine().get_property(layout_root, "barPosition").unwrap(),
        QmlValue::String("top".into())
    );
    assert_eq!(
        runtime.engine().get_property(layout_root, "effectiveBarWidth").unwrap(),
        QmlValue::Number(0.88)
    );
    runtime
        .engine_mut()
        .set_property(layout_root, "barPosition", "bottom")
        .unwrap();
    runtime.engine_mut().flush();
    assert_eq!(
        runtime
            .engine()
            .get_property(layout_root, "effectiveBarPosition")
            .unwrap(),
        QmlValue::String("bottom".into())
    );
    // Probes are recorded but never spawned (dry-run default).
    assert!(!runtime.process_log().is_empty());

    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    let spectrum = root.join("theme/SpectrumFeed.qml");
    let spectrum_root = runtime.load_file(&spectrum).unwrap();
    assert_eq!(runtime.engine().type_name(spectrum_root), Some("Item"));
    assert!(
        runtime.diagnostics().is_empty(),
        "{:?}",
        runtime.diagnostics()
    );
    assert_eq!(
        runtime.engine().get_property(spectrum_root, "visible").unwrap(),
        QmlValue::Bool(false)
    );
    assert_eq!(
        runtime.engine().get_property(spectrum_root, "clients").unwrap(),
        QmlValue::Number(0.0)
    );
    assert_eq!(
        runtime.engine().get_property(spectrum_root, "retryDelay").unwrap(),
        QmlValue::Number(1000.0)
    );
    assert_eq!(
        runtime.engine().get_property(spectrum_root, "spec").unwrap(),
        QmlValue::Array(Vec::new())
    );
    assert!(find_object_by_type(runtime.engine(), "FileView").is_some());
    assert!(
        find_object_by_type(runtime.engine(), "RawLevelSource").is_some(),
        "SpectrumFeed should instantiate RawLevelSource with the raw-levels-stream feature"
    );
    assert!(runtime.process_log().is_empty());
}

#[test]
fn kabuto_full_shell_loads_headless() {
    let Some(root) = kabuto_root() else {
        eprintln!("skipping: Kabuto root not found");
        return;
    };
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    let shell_root = runtime.load_file(root.join("shell.qml")).unwrap();
    assert_eq!(runtime.engine().type_name(shell_root), Some("ShellRoot"));
    assert_no_unknown_quickshell_types(&runtime);
    assert!(
        runtime.engine().object_ids().len() > 500,
        "unexpectedly small object tree: {}",
        runtime.engine().object_ids().len()
    );
    assert_eq!(count_component(runtime.engine(), "Bar"), 1);
    assert_eq!(count_component(runtime.engine(), "Dock"), 1);
    assert_eq!(count_component(runtime.engine(), "WallpaperLayer"), 1);
    assert_eq!(count_component(runtime.engine(), "ScreenCorners"), 1);
    assert!(find_object_by_type(runtime.engine(), "ShellRoot").is_some());
    assert!(find_object_by_type(runtime.engine(), "NotificationServer").is_some());
    assert!(find_object_by_type(runtime.engine(), "Variants").is_some());
    assert!(find_object_by_type(runtime.engine(), "Region").is_some());
    assert!(find_object_by_type(runtime.engine(), "IpcHandler").is_some());

    // Quickshell.execDetached and Process are recorded in dry-run only.
    let exec_log = runtime.exec_log();
    assert!(
        exec_log
            .iter()
            .any(|command| command.iter().any(|part| part.contains("kabuto-desktops-bootstrap"))),
        "expected dry-run execDetached call, got {exec_log:?}"
    );
    let process_log = runtime.process_log();
    assert!(!process_log.is_empty());
    assert!(process_log
        .iter()
        .any(|command| command.first().map(String::as_str) == Some("kabuto-state")));

    let manifest = runtime.manifest();
    let minimal = manifest.kabuto_minimum();
    let role_count = |role: &str| {
        minimal
            .iter()
            .filter(|window| window.role == role)
            .count()
    };
    assert_eq!(role_count("bar"), 1);
    assert_eq!(role_count("dock"), 1);
    assert_eq!(role_count("wallpaper"), 1);
    assert_eq!(role_count("corners"), 2);
    let bar = minimal
        .iter()
        .find(|window| window.role == "bar")
        .unwrap();
    assert_eq!(bar.kind, WindowKind::Panel);
    assert_eq!(bar.spec.namespace, "dock");
    assert_eq!(bar.spec.layer, Layer::Overlay);
    assert!(!bar.spec.focusable);
    assert_eq!(bar.spec.output.as_deref(), Some("KANI-1"));
    assert!(bar.spec.anchors.top && bar.spec.anchors.left && bar.spec.anchors.right);
    assert!(bar.spec.exclusive_zone.unwrap_or(0) > 0);
    assert!(bar.spec.size.unwrap().1 >= 40);

    let wallpaper = minimal
        .iter()
        .find(|window| window.role == "wallpaper")
        .unwrap();
    assert_eq!(wallpaper.spec.layer, Layer::Background);
    assert_eq!(wallpaper.spec.namespace, "utility");
    assert_eq!(wallpaper.spec.exclusive_zone, Some(-2));
    assert!(wallpaper.spec.anchors.top
        && wallpaper.spec.anchors.bottom
        && wallpaper.spec.anchors.left
        && wallpaper.spec.anchors.right);

    for corner in minimal.iter().filter(|window| window.role == "corners") {
        assert_eq!(corner.spec.layer, Layer::Overlay);
        assert_eq!(corner.spec.output.as_deref(), Some("KANI-1"));
        assert!(corner.spec.anchors.left && corner.spec.anchors.right);
    }
}

#[test]
fn kabuto_variants_instantiate_delegates_per_screen() {
    let Some(root) = kabuto_root() else {
        eprintln!("skipping: Kabuto root not found");
        return;
    };
    let config = RuntimeConfig::isolated().with_screens(vec![
        Screen::new("DP-1", 1920, 1080, 1.0, true),
        Screen::new("HDMI-A-1", 2560, 1440, 1.5, false),
    ]);
    let mut runtime = Runtime::with_config(config);
    runtime.load_file(root.join("shell.qml")).unwrap();
    assert_no_unknown_quickshell_types(&runtime);
    assert_eq!(count_component(runtime.engine(), "Bar"), 2);
    assert_eq!(count_component(runtime.engine(), "Dock"), 2);
    assert_eq!(count_component(runtime.engine(), "WallpaperLayer"), 2);
    assert_eq!(count_component(runtime.engine(), "ScreenCorners"), 2);
    assert_eq!(count_component(runtime.engine(), "CornerStrip"), 4);

    let manifest = runtime.manifest();
    let minimal = manifest.kabuto_minimum();
    let count = |role: &str| {
        minimal
            .iter()
            .filter(|window| window.role == role)
            .count()
    };
    assert_eq!(count("bar"), 2);
    assert_eq!(count("dock"), 2);
    assert_eq!(count("wallpaper"), 2);
    assert_eq!(count("corners"), 4);
    let outputs: std::collections::BTreeSet<String> = minimal
        .iter()
        .filter_map(|window| window.spec.output.clone())
        .collect();
    assert_eq!(
        outputs,
        ["DP-1".to_string(), "HDMI-A-1".to_string()]
            .into_iter()
            .collect()
    );
    let wallpaper_outputs: std::collections::BTreeSet<String> = minimal
        .iter()
        .filter(|window| window.role == "wallpaper")
        .filter_map(|window| window.spec.output.clone())
        .collect();
    assert_eq!(wallpaper_outputs.len(), 2);
    let corner_widths: std::collections::BTreeSet<u32> = minimal
        .iter()
        .filter(|window| window.role == "corners")
        .filter_map(|window| window.spec.size.map(|(width, _)| width))
        .collect();
    assert_eq!(corner_widths, [1920u32, 2560u32].into_iter().collect());
}

#[test]
fn kabuto_notch_manifest_when_handheld_enabled() {
    let Some(root) = kabuto_root() else {
        eprintln!("skipping: Kabuto root not found");
        return;
    };
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    runtime.load_file(root.join("shell.qml")).unwrap();
    let handheld = runtime
        .engine()
        .object_ids()
        .into_iter()
        .find(|id| {
            runtime
                .engine()
                .object(*id)
                .is_some_and(|object| object.component_name.as_deref() == Some("HandheldMode"))
        })
        .expect("HandheldMode singleton");
    runtime
        .engine_mut()
        .set_property(handheld, "enabled", QmlValue::Bool(true))
        .unwrap();
    runtime
        .engine_mut()
        .set_property(handheld, "loaded", QmlValue::Bool(true))
        .unwrap();
    runtime.engine_mut().flush();
    let manifest = runtime.manifest();
    let notches = manifest.windows_for_role("notch").count();
    assert_eq!(notches, 1, "{:?}", manifest.windows);
    let notch = manifest.windows_for_role("notch").next().unwrap();
    assert_eq!(notch.spec.layer, Layer::Overlay);
    assert_eq!(notch.spec.namespace, "utility");
    assert!(!notch.spec.focusable);
}
