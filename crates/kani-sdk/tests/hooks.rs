// SPDX-License-Identifier: AGPL-3.0-only
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use kani_sdk::{
    AssetProvider, DiagnosticSource, FontProvider, ImageData, ImageProvider, IpcHandler, KaniApp,
    KaniEvent, KaniSdkAdapter, LifecycleState, LogLevel, NativeService, PropertyKind, QmlValue,
    Scene, ServiceContext, ShellBuilder, StepReport, TypeMetadata,
};

mod common;
use common::{TempShell, root_number};

struct ProbeService {
    log: Arc<Mutex<Vec<String>>>,
    alive: Arc<AtomicUsize>,
}

impl ProbeService {
    fn new(log: Arc<Mutex<Vec<String>>>, alive: Arc<AtomicUsize>) -> Self {
        alive.fetch_add(1, Ordering::SeqCst);
        Self { log, alive }
    }
}

impl Drop for ProbeService {
    fn drop(&mut self) {
        self.alive.fetch_sub(1, Ordering::SeqCst);
    }
}

impl NativeService for ProbeService {
    fn name(&self) -> &str {
        "probe"
    }

    fn types(&self) -> Vec<TypeMetadata> {
        vec![
            TypeMetadata::new("SdkProbeService")
                .with_property("value", PropertyKind::Int, QmlValue::Number(0.0))
                .with_signal("changed", &[]),
        ]
    }

    fn attach(&mut self, ctx: &mut ServiceContext<'_>) -> Result<(), String> {
        self.log.lock().unwrap().push(String::from("attach"));
        ctx.warning(DiagnosticSource::Service, "probe attached");
        let log = self.log.clone();
        ctx.ipc
            .register(
                IpcHandler::new("probe").with_function("count", &[], "string", move |_| {
                    Ok(log.lock().unwrap().len().to_string())
                }),
            )
            .map_err(|err| err.to_string())
    }

    fn on_tick(&mut self, _ctx: &mut ServiceContext<'_>, _dt_ms: f64) {
        self.log.lock().unwrap().push(String::from("tick"));
    }

    fn on_reload(&mut self, _ctx: &mut ServiceContext<'_>, generation: u64) {
        self.log
            .lock()
            .unwrap()
            .push(format!("reload:{generation}"));
    }

    fn on_shutdown(&mut self, _ctx: &mut ServiceContext<'_>) {
        self.log.lock().unwrap().push(String::from("shutdown"));
    }
}

struct TestImageProvider;
impl ImageProvider for TestImageProvider {
    fn provide_image(&mut self, uri: &str) -> Option<ImageData> {
        if uri == "kani://pixel.png" {
            Some(ImageData {
                width: 2,
                height: 2,
                rgba: Arc::from(vec![255; 2 * 2 * 4].into_boxed_slice()),
            })
        } else {
            None
        }
    }
}

struct TestFontProvider;
impl FontProvider for TestFontProvider {
    fn provide_font(&mut self, uri: &str) -> Option<Vec<u8>> {
        (uri == "kani://font.ttf").then(|| vec![1, 2, 3, 4])
    }
}

struct TestAssetProvider;
impl AssetProvider for TestAssetProvider {
    fn provide_asset(&mut self, uri: &str) -> Option<Vec<u8>> {
        (uri == "kani://asset.bin").then(|| b"asset-bytes".to_vec())
    }
}

#[test]
fn services_types_scene_provider_ipc_and_assets() {
    let shell = TempShell::new("hooks");
    shell.write_shell(
        r#"
//@ pragma Mode: sdk
import QtQuick

MyWidget {
    id: root
    answer: 42
    property int ticks: 0

    SdkProbeService {
        id: probe
        value: 7
    }

    Timer {
        interval: 5
        repeat: true
        running: true
        onTriggered: root.ticks += 1
    }
}
"#,
    );

    let service_log = Arc::new(Mutex::new(Vec::new()));
    let alive = Arc::new(AtomicUsize::new(0));
    let diagnostics = Arc::new(Mutex::new(Vec::new()));
    let logs = Arc::new(Mutex::new(Vec::new()));
    let frames = Arc::new(Mutex::new(Vec::new()));

    let diagnostics_hook = diagnostics.clone();
    let log_sink = logs.clone();
    let frame_log = frames.clone();

    let mut app = KaniApp::builder()
        .with_shell_root(shell.root())
        .with_headless_size(160, 80)
        .with_env("KANI_HOOK", "1")
        .with_type_hook(|registry| {
            registry.register(
                TypeMetadata::new("MyWidget")
                    .with_property("answer", PropertyKind::Int, QmlValue::Number(0.0))
                    .with_default_property("data"),
            );
        })
        .with_service(ProbeService::new(service_log.clone(), alive.clone()))
        .with_ipc_handler(
            IpcHandler::new("builder")
                .with_function("ping", &[], "string", |_| Ok(String::from("pong"))),
        )
        .with_scene_hook(|ctx| {
            if ctx.window.width == 160 && ctx.window.height == 80 {
                let mut scene = Scene::new();
                let rect = scene.push_node(
                    None,
                    kani_sdk::NodeKind::Rect {
                        color: kani_render::Color::parse("#00ff00").unwrap(),
                        radius: 0.0,
                        border: None,
                        gradient: None,
                    },
                );
                scene.set_size(rect, 160.0, 80.0);
                Some(scene)
            } else {
                None
            }
        })
        .with_image_provider(TestImageProvider)
        .with_font_provider(TestFontProvider)
        .with_asset_provider(TestAssetProvider)
        .with_diagnostic_hook(move |diag| diagnostics_hook.lock().unwrap().push(diag.clone()))
        .with_log_sink(move |record| log_sink.lock().unwrap().push(record.clone()))
        .with_frame_callback(move |event| {
            frame_log.lock().unwrap().push((
                event.scene.len(),
                event.scene.visible_count(),
                event.info.tick,
            ));
        })
        .build();

    app.load().expect("custom types must load");
    assert_eq!(app.state(), LifecycleState::Loaded);
    assert_eq!(app.pragmas().get("Mode").map(String::as_str), Some("sdk"));
    let engine = app.engine().expect("engine");
    let root = engine.root().expect("root object");
    assert_eq!(engine.type_name(root), Some("MyWidget"));
    assert_eq!(
        engine.get_property(root, "answer").unwrap(),
        QmlValue::Number(42.0)
    );
    let probe = engine
        .object_ids()
        .into_iter()
        .find(|id| engine.type_name(*id) == Some("SdkProbeService"))
        .expect("service type object");
    assert_eq!(
        engine.get_property(probe, "value").unwrap(),
        QmlValue::Number(7.0)
    );

    app.start().expect("start");
    assert!(
        service_log
            .lock()
            .unwrap()
            .contains(&String::from("attach"))
    );
    assert!(
        diagnostics
            .lock()
            .unwrap()
            .iter()
            .any(|diag| diag.source == DiagnosticSource::Service
                && diag.severity == kani_sdk::SdkSeverity::Warning
                && diag.message == "probe attached")
    );
    assert!(
        logs.lock().unwrap().iter().any(|record| {
            record.level == LogLevel::Warn && record.target == "kani-sdk.service"
        })
    );

    assert_eq!(app.call_ipc("builder", "ping", &[]).unwrap(), "pong");
    let count_before = app.call_ipc("probe", "count", &[]).unwrap();
    // attach -> 1 entry; count returns log length.
    assert_eq!(count_before, "1");

    assert_eq!(app.resolve_image("kani://pixel.png").unwrap().width, 2);
    assert!(app.resolve_image("kani://none.png").is_none());
    assert_eq!(
        app.resolve_font("kani://font.ttf").unwrap(),
        vec![1, 2, 3, 4]
    );
    assert!(app.resolve_font("kani://none.ttf").is_none());
    assert_eq!(
        app.resolve_asset("kani://asset.bin").unwrap(),
        b"asset-bytes".to_vec()
    );
    assert!(app.resolve_asset("kani://none.bin").is_none());

    let report = app.step(10.0).expect("step");
    assert_eq!(report.tick, 1);
    assert_eq!(report.frames.len(), 1);
    assert_eq!(
        report.frames[0].scene_nodes, 1,
        "scene hook overrides document scene"
    );
    assert_eq!(report.frames[0].visible_nodes, 1);
    assert_eq!(root_number(&app, "ticks"), Some(2.0));
    assert_eq!(*frames.lock().unwrap(), vec![(1, 1, 1)]);
    assert!(service_log.lock().unwrap().contains(&String::from("tick")));
    assert_eq!(app.call_ipc("probe", "count", &[]).unwrap(), "2");

    // Manual reload invokes the service reload hook and preserves generation.
    app.reload().expect("reload");
    assert_eq!(app.generation(), 2);
    assert!(
        service_log
            .lock()
            .unwrap()
            .contains(&String::from("reload:2"))
    );

    app.stop().expect("stop");
    assert!(
        service_log
            .lock()
            .unwrap()
            .contains(&String::from("shutdown"))
    );
    assert_eq!(
        alive.load(Ordering::SeqCst),
        1,
        "service owned by app until drop"
    );
    drop(app);
    assert_eq!(alive.load(Ordering::SeqCst), 0, "service dropped with app");
    let shutdown_count = service_log
        .lock()
        .unwrap()
        .iter()
        .filter(|entry| entry.as_str() == "shutdown")
        .count();
    assert_eq!(shutdown_count, 1, "shutdown hook runs once");
    // Events include Diagnostic events for service warning.
    // (app was dropped, so inspect the callback logs instead.)
    assert!(frames.lock().unwrap().len() >= 1);
}

#[test]
fn reusable_adapter_wraps_builder_and_lifecycle() {
    let shell = TempShell::new("adapter");
    shell.write_shell(common::versioned_qml(1, "#101010"));

    struct RecordingAdapter {
        root: std::path::PathBuf,
        calls: Arc<Mutex<Vec<String>>>,
    }

    impl KaniSdkAdapter for RecordingAdapter {
        fn configure(&mut self, builder: ShellBuilder) -> ShellBuilder {
            self.calls.lock().unwrap().push(String::from("configure"));
            builder
                .with_shell_root(&self.root)
                .with_app_id("adapter.app")
                .with_env("FROM", "adapter")
        }

        fn attach(&mut self, app: &mut KaniApp) -> Result<(), String> {
            self.calls
                .lock()
                .unwrap()
                .push(format!("attach:{}", app.app_id()));
            Ok(())
        }

        fn before_step(&mut self, _app: &mut KaniApp, dt_ms: f64) {
            self.calls
                .lock()
                .unwrap()
                .push(format!("before_step:{dt_ms}"));
        }

        fn after_step(&mut self, _app: &mut KaniApp, report: &StepReport) {
            self.calls
                .lock()
                .unwrap()
                .push(format!("after_step:{}", report.tick));
        }

        fn before_shutdown(&mut self, _app: &mut KaniApp) {
            self.calls
                .lock()
                .unwrap()
                .push(String::from("before_shutdown"));
        }
    }

    let calls = Arc::new(Mutex::new(Vec::new()));
    let mut app = KaniApp::from_adapter(RecordingAdapter {
        root: shell.root().to_path_buf(),
        calls: calls.clone(),
    });
    assert_eq!(app.app_id(), "adapter.app");
    assert_eq!(app.env().get("FROM").map(String::as_str), Some("adapter"));
    app.start().expect("auto load + start");
    assert_eq!(root_number(&app, "version"), Some(1.0));
    app.step(12.0).expect("step");
    app.stop().expect("stop");
    drop(app);
    let calls = calls.lock().unwrap().clone();
    assert_eq!(
        calls,
        vec![
            "configure".to_string(),
            "attach:adapter.app".to_string(),
            "before_step:12".to_string(),
            "after_step:1".to_string(),
            "before_shutdown".to_string(),
        ]
    );
}

#[test]
fn service_type_registration_in_strict_engine_not_required_but_metadata_visible() {
    // Sanity check that the SDK re-exports all metadata types shell authors
    // need for hooks without depending on internal crates.
    let shell = TempShell::new("metadata");
    shell.write_shell(common::versioned_qml(1, "#101010"));
    let mut app = KaniApp::builder().with_shell_root(shell.root()).build();
    app.load().unwrap();
    app.start().unwrap();
    let events = app.take_events();
    assert!(
        events
            .iter()
            .any(|event| matches!(event, KaniEvent::Started { .. }))
    );
    let engine = app.engine().unwrap();
    assert!(engine.types().contains("PanelWindow"));
    assert!(engine.types().contains("FileView"));
    assert!(engine.types().contains("IpcHandler"));
}
