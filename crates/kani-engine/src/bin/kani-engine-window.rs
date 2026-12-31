// SPDX-License-Identifier: AGPL-3.0-only
//! Live layer-shell demo: a real window rendered with wgpu.
//!
//! This binary only connects to the live Wayland compositor when explicitly
//! executed; tests never invoke it. It creates a `zwlr_layer_shell_v1`
//! surface from `kani-wayland::WindowSpec`, turns its `SurfaceHandle` into a
//! `wgpu::Surface` through `kani-render`, loads a QML document with
//! `qml-runtime` and presents an animated scene until the compositor closes
//! the surface or Escape is pressed.

use std::process::ExitCode;
use std::sync::Arc;
use std::time::{Duration, Instant};

use kani_engine::QmlDocument;
use kani_render::Renderer;
use kani_wayland::{
    Anchors, KeyboardInteractivity, Layer, Margins, SurfacePhase, WaylandClient, WindowSpec,
};

const DEMO_QML: &str = r##"
import QtQuick
Rectangle {
    width: 320
    height: 180
    color: "#111827"
    radius: 12
    Rectangle {
        width: 120
        height: 80
        radius: 12
        color: "#3b82f6"
        y: 30
        x: 20
        NumberAnimation on x {
            from: 20
            to: 180
            duration: 1000
            loops: 1
        }
    }
    Text {
        x: 20
        y: 130
        text: "Kani Rust engine on layer-shell + wgpu"
        color: "#e5e7eb"
        font.pixelSize: 20
    }
}
"##;

struct Args {
    qml: Option<String>,
    namespace: String,
    layer: Layer,
    width: u32,
    height: u32,
    output: Option<String>,
}

fn parse_args() -> Result<Args, String> {
    let mut args = Args {
        qml: None,
        namespace: "kani-rs-demo".to_string(),
        layer: Layer::Overlay,
        width: 320,
        height: 180,
        output: None,
    };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--qml" => args.qml = Some(it.next().ok_or("--qml needs a path")?),
            "--namespace" => args.namespace = it.next().ok_or("--namespace needs a value")?,
            "--layer" => {
                let value = it.next().ok_or("--layer needs a value")?;
                args.layer = match value.as_str() {
                    "background" => Layer::Background,
                    "bottom" => Layer::Bottom,
                    "top" => Layer::Top,
                    "overlay" => Layer::Overlay,
                    other => return Err(format!("unknown layer {other}")),
                };
            }
            "--width" => {
                args.width = it
                    .next()
                    .ok_or("--width needs a value")?
                    .parse()
                    .map_err(|_| "--width must be an integer")?;
            }
            "--height" => {
                args.height = it
                    .next()
                    .ok_or("--height needs a value")?
                    .parse()
                    .map_err(|_| "--height must be an integer")?;
            }
            "--output" => args.output = Some(it.next().ok_or("--output needs a name")?),
            "-h" | "--help" => {
                println!(
                    "usage: kani-engine-window [--qml FILE] [--namespace NAME] [--layer background|bottom|top|overlay] [--width N] [--height N] [--output CONNECTOR]"
                );
                std::process::exit(0);
            }
            other => return Err(format!("unknown option {other}")),
        }
    }
    Ok(args)
}

fn run(args: &Args) -> Result<(), Box<dyn std::error::Error>> {
    let mut document = QmlDocument::new();
    if let Some(path) = &args.qml {
        document.load_file(path)?;
    } else {
        document.load_str(DEMO_QML)?;
    }

    let mut spec = WindowSpec::for_namespace(&args.namespace)
        .with_layer(args.layer)
        .with_anchors(Anchors::TOP | Anchors::LEFT)
        .with_size(args.width, args.height)
        .with_margins(Margins::all(0))
        .with_exclusive_zone(0)
        .with_keyboard_interactivity(KeyboardInteractivity::OnDemand)
        .with_scale(1.0);
    if let Some(output) = &args.output {
        spec = spec.with_output(output.clone());
    }

    let mut client = WaylandClient::connect_with_config(kani_wayland::StateConfig {
        shm_fallback: false,
        ..kani_wayland::StateConfig::default()
    })?;
    let surface = client.create_surface(spec)?;
    client.flush()?;
    for _ in 0..20 {
        client.roundtrip()?;
        let phase = client.state().surface(surface).map(|s| s.phase);
        if matches!(phase, Some(SurfacePhase::Mapped) | Some(SurfacePhase::Reloading)) {
            break;
        }
        if matches!(phase, Some(SurfacePhase::Closed) | Some(SurfacePhase::Destroyed)) {
            return Err("compositor closed the initial surface".into());
        }
    }
    let handle = client
        .surface_handle(surface)
        .ok_or("surface handle unavailable")?;
    let mut renderer = Renderer::new_surface(Arc::new(handle), args.width, args.height)?;

    let mut last = Instant::now();
    let frame = Duration::from_millis(16);
    loop {
        client.dispatch_pending()?;

        let phase = client.state().surface(surface).map(|s| s.phase);
        if matches!(phase, Some(SurfacePhase::Closed) | Some(SurfacePhase::Destroyed) | None) {
            break;
        }
        if let Some(key) = client.state().last_key() {
            if key.key == 1 && key.state == kani_wayland::KeyState::Pressed {
                break;
            }
        }

        let elapsed = last.elapsed();
        last = Instant::now();
        document.tick(elapsed.as_secs_f64() * 1000.0);
        renderer.render_surface(document.scene())?;
        client.flush()?;

        let spent = last.elapsed();
        if spent < frame {
            std::thread::sleep(frame - spent);
        }
    }

    let _ = client.close_surface(surface);
    let _ = client.flush();
    Ok(())
}

fn main() -> ExitCode {
    match parse_args().and_then(|args| run(&args).map_err(|e| e.to_string())) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("kani-engine-window: {err}");
            ExitCode::FAILURE
        }
    }
}
