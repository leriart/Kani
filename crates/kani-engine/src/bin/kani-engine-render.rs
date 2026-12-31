// SPDX-License-Identifier: AGPL-3.0-only
//! Headless QML -> wgpu renderer for screenshots and smoke checks.

use std::path::PathBuf;
use std::process::ExitCode;

use kani_engine::HeadlessShell;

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
        }
    }
    Text {
        x: 20
        y: 130
        text: "Kani Rust engine"
        color: "#e5e7eb"
        font.pixelSize: 20
    }
}
"##;

struct Args {
    qml: Option<PathBuf>,
    width: u32,
    height: u32,
    tick_ms: f64,
    out: Option<PathBuf>,
    list_diagnostics: bool,
}

fn parse_args() -> Result<Args, String> {
    let mut args = Args {
        qml: None,
        width: 320,
        height: 180,
        tick_ms: 0.0,
        out: None,
        list_diagnostics: false,
    };
    let mut it = std::env::args().skip(1);
    while let Some(arg) = it.next() {
        match arg.as_str() {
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
            "--tick" => {
                args.tick_ms = it
                    .next()
                    .ok_or("--tick needs milliseconds")?
                    .parse()
                    .map_err(|_| "--tick must be a number")?;
            }
            "--out" => {
                args.out = Some(PathBuf::from(it.next().ok_or("--out needs a path")?));
            }
            "--diagnostics" => args.list_diagnostics = true,
            "-h" | "--help" => {
                println!(
                    "usage: kani-engine-render [--width N] [--height N] [--tick MS] [--out FILE.png] [--diagnostics] [QML]"
                );
                std::process::exit(0);
            }
            other if other.starts_with('-') => return Err(format!("unknown option {other}")),
            path => {
                if args.qml.is_some() {
                    return Err("only one QML file is supported".into());
                }
                args.qml = Some(PathBuf::from(path));
            }
        }
    }
    Ok(args)
}

fn run(args: &Args) -> Result<(), Box<dyn std::error::Error>> {
    let mut shell = HeadlessShell::new(args.width, args.height)?;
    if let Some(path) = &args.qml {
        shell.load_file(path)?;
    } else {
        shell.load_str(DEMO_QML)?;
    }
    if args.tick_ms > 0.0 {
        shell.tick(args.tick_ms);
    }
    let pixels = shell.render_rgba()?;
    let stats = shell.stats().clone();
    println!(
        "kani-engine-render: {}x{} nodes={} visible={} draw_calls={} textures={} vram_estimate={}B",
        args.width,
        args.height,
        stats.nodes,
        stats.visible_nodes,
        stats.draw_calls,
        stats.textures,
        stats.vram_estimate_bytes
    );
    if args.list_diagnostics {
        for diagnostic in shell.diagnostics() {
            println!("diagnostic: {diagnostic}");
        }
    }
    if let Some(out) = &args.out {
        image::save_buffer(
            out,
            &pixels,
            args.width,
            args.height,
            image::ExtendedColorType::Rgba8,
        )?;
        println!("wrote {}", out.display());
    }
    Ok(())
}

fn main() -> ExitCode {
    match parse_args().and_then(|args| run(&args).map_err(|e| e.to_string())) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("kani-engine-render: {err}");
            ExitCode::FAILURE
        }
    }
}
