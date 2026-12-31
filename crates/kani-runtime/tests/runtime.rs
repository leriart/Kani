use qml_runtime::{ObjectId, QmlValue};
use kani_runtime::{Runtime, RuntimeConfig, Screen};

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

#[test]
fn quickshell_singleton_exposes_headless_api() {
    let mut config = RuntimeConfig::isolated()
        .with_screens(vec![Screen::new("DP-1", 1920, 1080, 1.0, true)])
        .with_env("HOME", "/home/tester")
        .with_icon("folder", "/usr/share/icons/folder.svg");
    config.allowed_processes.clear();
    let mut runtime = Runtime::with_config(config);
    let root = runtime
        .load_str(
            r#"
            import Quickshell
            ShellRoot {
                id: root
                property string envHome: Quickshell.env("HOME")
                property string envMissing: Quickshell.env("KANI_MISSING_ENV_XYZ")
                property bool has03: Quickshell.hasVersion(0, 3, [])
                property bool hasFeature: Quickshell.hasVersion(0, 3, ["raw-levels-stream"])
                property bool noFeature: Quickshell.hasVersion(0, 3, ["definitely-missing"])
                property bool tooNew: Quickshell.hasVersion(9, 9, [])
                property string icon: Quickshell.iconPath("folder")
                property string fallback: Quickshell.iconPath("missing", "fallback.png")
                property bool themeIcon: Quickshell.hasThemeIcon("folder")
                property bool missingIcon: Quickshell.hasThemeIcon("missing")
                property int screenCount: Quickshell.screens.length
                property string screenName: Quickshell.screens[0].name
                property int screenWidth: Quickshell.screens[0].width
                property int screenHeight: Quickshell.screens[0].height
                property real screenScale: Quickshell.screens[0].scale
                property bool screenPrimary: Quickshell.screens[0].primary
                property string clipboard: Quickshell.clipboardText
                property var hyprland: Hyprland
                property int hyprCalls: 0
                function runExec() { Quickshell.execDetached(["kabuto-wm", "overview"]); }
                function retire() { Quickshell._retire(null); GC(); }
                function setClipboard(value) { Quickshell.clipboardText = value; }
                function dispatchHyprland() { Hyprland.dispatch("workspace", "1"); hyprCalls += 1; }
            }
            "#,
        )
        .unwrap();
    assert_eq!(runtime.engine().type_name(root), Some("ShellRoot"));
    assert_eq!(
        runtime.engine().get_property(root, "envHome").unwrap(),
        QmlValue::String("/home/tester".into())
    );
    assert_eq!(
        runtime.engine().get_property(root, "envMissing").unwrap(),
        QmlValue::String(String::new())
    );
    assert_eq!(runtime.engine().get_property(root, "has03").unwrap(), QmlValue::Bool(true));
    assert_eq!(runtime.engine().get_property(root, "hasFeature").unwrap(), QmlValue::Bool(true));
    assert_eq!(runtime.engine().get_property(root, "noFeature").unwrap(), QmlValue::Bool(false));
    assert_eq!(runtime.engine().get_property(root, "tooNew").unwrap(), QmlValue::Bool(false));
    assert_eq!(
        runtime.engine().get_property(root, "icon").unwrap(),
        QmlValue::String("/usr/share/icons/folder.svg".into())
    );
    assert_eq!(
        runtime.engine().get_property(root, "fallback").unwrap(),
        QmlValue::String("fallback.png".into())
    );
    assert_eq!(runtime.engine().get_property(root, "themeIcon").unwrap(), QmlValue::Bool(true));
    assert_eq!(runtime.engine().get_property(root, "missingIcon").unwrap(), QmlValue::Bool(false));
    assert_eq!(runtime.engine().get_property(root, "screenCount").unwrap(), QmlValue::Number(1.0));
    assert_eq!(
        runtime.engine().get_property(root, "screenName").unwrap(),
        QmlValue::String("DP-1".into())
    );
    assert_eq!(runtime.engine().get_property(root, "screenWidth").unwrap(), QmlValue::Number(1920.0));
    assert_eq!(runtime.engine().get_property(root, "screenHeight").unwrap(), QmlValue::Number(1080.0));
    assert_eq!(runtime.engine().get_property(root, "screenScale").unwrap(), QmlValue::Number(1.0));
    assert_eq!(runtime.engine().get_property(root, "screenPrimary").unwrap(), QmlValue::Bool(true));
    assert_eq!(
        runtime.engine().get_property(root, "clipboard").unwrap(),
        QmlValue::String(String::new())
    );
    assert!(matches!(
        runtime.engine().get_property(root, "hyprland").unwrap(),
        QmlValue::Object(_)
    ));

    runtime.engine_mut().invoke(root, "runExec", vec![]).unwrap();
    runtime.engine_mut().invoke(root, "retire", vec![]).unwrap();
    runtime.engine_mut().invoke(root, "dispatchHyprland", vec![]).unwrap();
    runtime
        .engine_mut()
        .invoke(root, "setClipboard", vec![QmlValue::String("hola".into())])
        .unwrap();
    assert_eq!(
        runtime.exec_log(),
        vec![vec!["kabuto-wm".to_string(), "overview".to_string()]]
    );
    assert_eq!(runtime.clipboard_text(), "hola");
    assert_eq!(
        runtime.engine().get_property(root, "hyprCalls").unwrap(),
        QmlValue::Number(1.0)
    );
    assert!(runtime.diagnostics().is_empty(), "{:?}", runtime.diagnostics());

    runtime.set_screens(vec![
        Screen::new("DP-1", 1920, 1080, 1.0, true),
        Screen::new("HDMI-A-1", 2560, 1440, 1.5, false),
    ]);
    runtime.engine_mut().flush();
    assert_eq!(
        runtime.engine().get_property(root, "screenCount").unwrap(),
        QmlValue::Number(2.0)
    );
    assert_eq!(runtime.screens().len(), 2);
}

#[test]
fn variants_instantiate_per_model_item_and_select_by_width() {
    let mut runtime = Runtime::with_config(
        RuntimeConfig::isolated().with_screens(vec![
            Screen::new("DP-1", 1920, 1080, 1.0, true),
            Screen::new("HDMI-A-1", 2560, 1440, 1.5, false),
        ]),
    );
    let root = runtime
        .load_str(
            r#"
            import QtQuick
            import Quickshell
            Item {
                id: root
                Variants {
                    id: screensVariants
                    model: Quickshell.screens
                    delegate: Item {
                        required property var modelData
                        property string screenName: modelData.name
                    }
                }
                Variants {
                    id: widthVariants
                    model: [
                        { key: "wide", available: true, minWidth: 600 },
                        { key: "narrow", available: true, maxWidth: 599 }
                    ]
                    availableWidth: 800
                    delegate: Item {
                        required property var modelData
                        property string optionKey: modelData.key
                    }
                }
                function screenNames() {
                    const out = [];
                    for (let i = 0; i < screensVariants.count; ++i)
                        out.push(screensVariants.itemAt(i).screenName);
                    return out;
                }
                function options() {
                    const out = [];
                    for (let i = 0; i < widthVariants.count; ++i)
                        out.push(widthVariants.itemAt(i).optionKey);
                    return out;
                }
                function selectedIndex() { return widthVariants.currentIndex; }
                function setWidth(value) { widthVariants.availableWidth = value; }
            }
            "#,
        )
        .unwrap();
    let screens_variants = find_id(&runtime, "screensVariants");
    let width_variants = find_id(&runtime, "widthVariants");
    assert_eq!(
        runtime.engine().get_property(screens_variants, "count").unwrap(),
        QmlValue::Number(2.0)
    );
    let screen_names = runtime.engine_mut().invoke(root, "screenNames", vec![]).unwrap();
    assert_eq!(
        screen_names,
        QmlValue::Array(vec![
            QmlValue::String("DP-1".into()),
            QmlValue::String("HDMI-A-1".into())
        ])
    );
    let options = runtime.engine_mut().invoke(root, "options", vec![]).unwrap();
    assert_eq!(
        options,
        QmlValue::Array(vec![
            QmlValue::String("wide".into()),
            QmlValue::String("narrow".into())
        ])
    );
    assert_eq!(
        runtime.engine().get_property(width_variants, "currentIndex").unwrap(),
        QmlValue::Number(0.0)
    );
    runtime
        .engine_mut()
        .invoke(root, "setWidth", vec![QmlValue::Number(400.0)])
        .unwrap();
    runtime.engine_mut().flush();
    assert_eq!(
        runtime.engine().get_property(width_variants, "currentIndex").unwrap(),
        QmlValue::Number(1.0)
    );
    // A new screen set re-evaluates the Quickshell.screens binding and count.
    runtime.set_screens(vec![Screen::new("DP-1", 1920, 1080, 1.0, true)]);
    runtime.engine_mut().flush();
    assert_eq!(
        runtime.engine().get_property(screens_variants, "count").unwrap(),
        QmlValue::Number(1.0)
    );
}

#[test]
fn fileview_reads_virtual_files_and_json_adapter_syncs() {
    let mut runtime = Runtime::with_config(
        RuntimeConfig::isolated()
            .with_file("/virtual/settings.json", r#"{"enabled": true, "count": 4}"#),
    );
    let root = runtime
        .load_str(
            r#"
            import QtQuick
            import Quickshell.Io
            QtObject {
                id: root
                property int loadedCount: 0
                property int failedCount: 0
                property int changedCount: 0
                property int savedCount: 0
                FileView {
                    id: file
                    preload: false
                    path: "/virtual/settings.json"
                    watchChanges: true
                    onLoaded: root.loadedCount += 1
                    onLoadFailed: root.failedCount += 1
                    onFileChanged: root.changedCount += 1
                    onSaved: root.savedCount += 1
                    JsonAdapter {
                        id: adapter
                        property bool enabled: false
                        property int count: 0
                    }
                }
                function load() { file.reload(); }
                function write(value) { file.setText(value); }
            }
            "#,
        )
        .unwrap();
    let file = find_id(&runtime, "file");
    let adapter = find_id(&runtime, "adapter");
    runtime.engine_mut().invoke(root, "load", vec![]).unwrap();
    runtime.engine_mut().flush();
    assert_eq!(runtime.engine().get_property(root, "loadedCount").unwrap(), QmlValue::Number(1.0));
    assert_eq!(
        runtime.engine().get_property(file, "text").unwrap(),
        QmlValue::String(r#"{"enabled": true, "count": 4}"#.into())
    );
    assert_eq!(runtime.engine().get_property(file, "loaded").unwrap(), QmlValue::Bool(true));
    assert_eq!(runtime.engine().get_property(adapter, "enabled").unwrap(), QmlValue::Bool(true));
    assert_eq!(runtime.engine().get_property(adapter, "count").unwrap(), QmlValue::Number(4.0));

    runtime
        .engine_mut()
        .invoke(root, "write", vec![QmlValue::String("written".into())])
        .unwrap();
    runtime.engine_mut().flush();
    assert_eq!(runtime.engine().get_property(root, "savedCount").unwrap(), QmlValue::Number(1.0));
    assert_eq!(runtime.file_contents("/virtual/settings.json").as_deref(), Some("written"));
    assert_eq!(
        runtime.engine().get_property(file, "text").unwrap(),
        QmlValue::String("written".into())
    );
}

#[test]
fn fileview_blocks_writes_outside_injected_or_allowed_temp() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    let root = runtime
        .load_str(
            r#"
            import QtQuick
            import Quickshell.Io
            QtObject {
                id: root
                property int saveFailed: 0
                FileView {
                    id: file
                    path: "/outside/not-allowed.txt"
                    blockWrites: true
                    onSaveFailed: root.saveFailed += 1
                }
                function write() { file.setText("data"); }
            }
            "#,
        )
        .unwrap();
    let _ = root;
    runtime.engine_mut().invoke(root, "write", vec![]).unwrap();
    runtime.engine_mut().flush();
    assert_eq!(runtime.engine().get_property(root, "saveFailed").unwrap(), QmlValue::Number(1.0));
    assert!(runtime.file_contents("/outside/not-allowed.txt").is_none());

    // Writes are allowed to an explicitly configured temp root.
    let temp = std::env::temp_dir().join(format!("kani-runtime-write-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&temp);
    std::fs::create_dir_all(&temp).unwrap();
    let target = temp.join("allowed.txt");
    let mut config = RuntimeConfig::isolated().with_write_root(&temp);
    config.files.remove(&target.to_string_lossy().into_owned());
    let mut runtime = Runtime::with_config(config);
    let source = format!(
        r#"
        import QtQuick
        import Quickshell.Io
        QtObject {{
            id: root
            property int saved: 0
            FileView {{
                id: file
                path: "{}"
                onSaved: root.saved += 1
            }}
            function write() {{ file.setText("allowed"); }}
        }}
        "#,
        target.display()
    );
    let root = runtime.load_str(&source).unwrap();
    runtime.engine_mut().invoke(root, "write", vec![]).unwrap();
    runtime.engine_mut().flush();
    assert_eq!(runtime.engine().get_property(root, "saved").unwrap(), QmlValue::Number(1.0));
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "allowed");
    let _ = std::fs::remove_dir_all(&temp);
}

#[test]
fn process_is_dry_run_by_default_and_collectors_work_for_allowed_commands() {
    let mut runtime = Runtime::with_config(
        RuntimeConfig::isolated()
            .with_allowed_process("echo")
            .with_allowed_process("printf"),
    );
    let root = runtime
        .load_str(
            r#"
            import QtQuick
            import Quickshell.Io
            QtObject {
                id: root
                property int dryFinished: 0
                property string dryStage: ""
                property string echoText: ""
                property int rawFrames: 0
                property var lines: []
                Process {
                    id: dry
                    command: ["kabuto-wm", "windows"]
                    stdout: StdioCollector {
                        id: dryOut
                        onStreamFinished: root.echoText = text
                    }
                    onExited: {
                        root.dryFinished += 1;
                        root.dryStage = "exited";
                    }
                }
                Process {
                    id: echoProc
                    command: ["echo", "hi"]
                    stdout: StdioCollector {
                        id: echoOut
                        onStreamFinished: root.echoText = text
                    }
                }
                Process {
                    id: printfProc
                    command: ["printf", "one\ntwo\n"]
                    stdout: SplitParser {
                        id: parser
                        onRead: function(line) { root.lines.push(line); }
                    }
                }
                RawLevelSource {
                    id: raw
                    bands: 4
                    framerate: 30
                }
                function runDry() { dry.running = true; }
                function runEcho() { echoProc.running = true; }
                function runPrintf() { printfProc.running = true; }
                function startRaw() { raw.running = true; }
                function stopRaw() { raw.running = false; }
            }
            "#,
        )
        .unwrap();
    let echo_collector = find_id(&runtime, "echoOut");
    let raw_source = find_id(&runtime, "raw");
    runtime.engine_mut().invoke(root, "runDry", vec![]).unwrap();
    runtime.engine_mut().flush();
    assert_eq!(runtime.engine().get_property(root, "dryFinished").unwrap(), QmlValue::Number(1.0));
    assert_eq!(
        runtime.engine().get_property(root, "dryStage").unwrap(),
        QmlValue::String("exited".into())
    );
    assert_eq!(
        runtime.process_log(),
        vec![vec!["kabuto-wm".to_string(), "windows".to_string()]]
    );

    runtime.engine_mut().invoke(root, "runEcho", vec![]).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    loop {
        runtime.engine_mut().flush();
        if runtime.engine().get_property(echo_collector, "text").ok()
            == Some(QmlValue::String("hi\n".into()))
            && runtime.engine().get_property(root, "echoText").ok()
                == Some(QmlValue::String("hi\n".into()))
        {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for echo collector"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(
        runtime.engine().get_property(echo_collector, "text").unwrap(),
        QmlValue::String("hi\n".into())
    );
    assert_eq!(
        runtime.engine().get_property(root, "echoText").unwrap(),
        QmlValue::String("hi\n".into())
    );

    runtime.engine_mut().invoke(root, "runPrintf", vec![]).unwrap();
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    loop {
        runtime.engine_mut().flush();
        if runtime.engine().get_property(root, "lines").ok()
            == Some(QmlValue::Array(vec![
                QmlValue::String("one".into()),
                QmlValue::String("two".into()),
            ]))
        {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting for printf lines"
        );
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    assert_eq!(
        runtime.engine().get_property(root, "lines").unwrap(),
        QmlValue::Array(vec![
            QmlValue::String("one".into()),
            QmlValue::String("two".into())
        ])
    );

    let log_before_raw = runtime.process_log().len();
    runtime.engine_mut().invoke(root, "startRaw", vec![]).unwrap();
    runtime.engine_mut().flush();
    assert_eq!(
        runtime.engine().get_property(raw_source, "running").unwrap(),
        QmlValue::Bool(true)
    );
    assert_eq!(runtime.process_log().len(), log_before_raw);
    runtime.engine_mut().invoke(root, "stopRaw", vec![]).unwrap();
    runtime.engine_mut().flush();
    assert_eq!(
        runtime.engine().get_property(raw_source, "running").unwrap(),
        QmlValue::Bool(false)
    );
    assert!(runtime.diagnostics().is_empty(), "{:?}", runtime.diagnostics());
}

#[test]
fn window_types_project_to_specs() {
    let mut runtime = Runtime::with_config(RuntimeConfig::isolated());
    let root = runtime
        .load_str(
            r##"
            import QtQuick
            import Quickshell
            import Quickshell.Wayland
            Item {
                id: root
                PanelWindow {
                    id: panel
                    screen: Quickshell.screens[0]
                    visible: true
                    color: "#101010"
                    exclusiveZone: 32
                    focusable: false
                    implicitWidth: 1920
                    implicitHeight: 40
                    anchors { top: true; left: true; right: true }
                    WlrLayershell.layer: WlrLayer.Top
                    WlrLayershell.namespace: "panel-test"
                    WlrLayershell.keyboardFocus: WlrKeyboardFocus.None
                }
                FloatingWindow {
                    id: floating
                    title: "Float"
                    x: 10
                    y: 20
                    width: 320
                    height: 200
                    visible: true
                }
                PopupWindow {
                    id: popup
                    visible: true
                    implicitWidth: 100
                    implicitHeight: 50
                    anchor.item: floating
                    anchor.rect.x: 5
                    anchor.rect.y: 6
                    anchor.gravity: Edges.Bottom
                }
            }
            "##,
        )
        .unwrap();
    let _ = root;
    assert!(runtime.diagnostics().is_empty(), "{:?}", runtime.diagnostics());
    let manifest = runtime.manifest();
    assert_eq!(manifest.windows.len(), 3);
    let panel = manifest
        .windows
        .iter()
        .find(|window| window.type_name == "PanelWindow")
        .unwrap();
    assert_eq!(panel.spec.namespace, "panel-test");
    assert_eq!(panel.spec.layer, kani_runtime::Layer::Top);
    assert_eq!(panel.spec.exclusive_zone, Some(32));
    assert!(panel.spec.anchors.top && panel.spec.anchors.left && panel.spec.anchors.right);
    assert_eq!(panel.spec.size, Some((1920, 40)));
    let floating = manifest
        .windows
        .iter()
        .find(|window| window.type_name == "FloatingWindow")
        .unwrap();
    assert_eq!(floating.spec.size, Some((320, 200)));
    assert_eq!((floating.spec.margins.left, floating.spec.margins.top), (10, 20));
    let popup = manifest
        .windows
        .iter()
        .find(|window| window.type_name == "PopupWindow")
        .unwrap();
    assert_eq!(popup.kind, kani_runtime::WindowKind::Popup);
    assert_eq!(popup.spec.size, Some((100, 50)));
}
