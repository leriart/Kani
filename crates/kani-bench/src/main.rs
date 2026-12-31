// SPDX-License-Identifier: AGPL-3.0-only
//! Command-line frontend for `kani-bench`.

use std::path::PathBuf;
use std::process::ExitCode;

use kani_bench::{
    BenchCommand, BenchConfig, default_kabuto_root, default_kani_root, run_report,
};

const USAGE: &str = "usage: kani-bench <command> [options]\n\
\n\
commands:\n\
  all        run every section (default for scripts/bench.sh)\n\
  parse      corpus read+parse throughput (Kani + Kabuto QML)\n\
  startup    cold vs warm QML startup with persistent disk cache\n\
  async      async Loader time-slicing vs synchronous loading\n\
  render     headless wgpu offscreen renderer benchmark\n\
  memory     renderer cache stress, bounds and reclaim\n\
  footprint  binary/bundle/source footprint\n\
\n\
options:\n\
  --json              emit deterministic JSON instead of human tables\n\
  --quick             fast run (1 run, 8 frames, no full shell load)\n\
  --runs N            repetitions per measurement (default 3, quick 1)\n\
  --frames N          renderer frames per run (default 30, quick 8)\n\
  --output FILE       write the report to FILE instead of stdout\n\
  --kani-root PATH    Kani workspace root (default: discovered workspace)\n\
  --kabuto-root PATH  Kabuto Shell checkout (default: env/sibling path)\n\
  --binary PATH       binary for the footprint section (default: release/Kani sibling)\n\
  --qt-bundle PATH    old Qt bundle archive for size comparison\n\
  --no-shell          skip the full Kabuto shell.qml startup fixture\n\
  -h, --help          show this help\n\
  -V, --version       show tool version\n";

struct CliOptions {
    command: BenchCommand,
    json: bool,
    output: Option<PathBuf>,
    config: BenchConfig,
}

fn parse_args(args: &[String]) -> Result<Option<CliOptions>, String> {
    let mut command: Option<BenchCommand> = None;
    let mut json = false;
    let mut quick = false;
    let mut no_shell = false;
    let mut runs: Option<usize> = None;
    let mut frames: Option<usize> = None;
    let mut output: Option<PathBuf> = None;
    let mut kani_root: Option<PathBuf> = None;
    let mut kabuto_root: Option<PathBuf> = None;
    let mut binary: Option<PathBuf> = None;
    let mut qt_bundle: Option<PathBuf> = None;

    let mut index = 0usize;
    while index < args.len() {
        let arg = args[index].as_str();
        match arg {
            "-h" | "--help" => {
                print!("{USAGE}");
                return Ok(None);
            }
            "-V" | "--version" => {
                println!("kani-bench {}", env!("CARGO_PKG_VERSION"));
                return Ok(None);
            }
            "all" => set_command(&mut command, BenchCommand::All)?,
            "parse" => set_command(&mut command, BenchCommand::Parse)?,
            "startup" => set_command(&mut command, BenchCommand::Startup)?,
            "async" => set_command(&mut command, BenchCommand::Async)?,
            "render" => set_command(&mut command, BenchCommand::Render)?,
            "memory" => set_command(&mut command, BenchCommand::Memory)?,
            "footprint" => set_command(&mut command, BenchCommand::Footprint)?,
            "--json" => json = true,
            "--quick" => quick = true,
            "--no-shell" => no_shell = true,
            "--runs" => {
                index += 1;
                let raw = args
                    .get(index)
                    .ok_or_else(|| "--runs requires a value".to_string())?;
                let value: usize = raw
                    .parse()
                    .map_err(|_| format!("invalid --runs value '{raw}'"))?;
                if value == 0 {
                    return Err("--runs expects a positive integer".to_string());
                }
                runs = Some(value);
            }
            "--frames" => {
                index += 1;
                let raw = args
                    .get(index)
                    .ok_or_else(|| "--frames requires a value".to_string())?;
                let value: usize = raw
                    .parse()
                    .map_err(|_| format!("invalid --frames value '{raw}'"))?;
                if value == 0 {
                    return Err("--frames expects a positive integer".to_string());
                }
                frames = Some(value);
            }
            "--output" => {
                index += 1;
                let raw = args
                    .get(index)
                    .ok_or_else(|| "--output requires a path".to_string())?;
                output = Some(PathBuf::from(raw));
            }
            "--kani-root" => {
                index += 1;
                let raw = args
                    .get(index)
                    .ok_or_else(|| "--kani-root requires a path".to_string())?;
                kani_root = Some(PathBuf::from(raw));
            }
            "--kabuto-root" => {
                index += 1;
                let raw = args
                    .get(index)
                    .ok_or_else(|| "--kabuto-root requires a path".to_string())?;
                kabuto_root = Some(PathBuf::from(raw));
            }
            "--binary" => {
                index += 1;
                let raw = args
                    .get(index)
                    .ok_or_else(|| "--binary requires a path".to_string())?;
                binary = Some(PathBuf::from(raw));
            }
            "--qt-bundle" => {
                index += 1;
                let raw = args
                    .get(index)
                    .ok_or_else(|| "--qt-bundle requires a path".to_string())?;
                qt_bundle = Some(PathBuf::from(raw));
            }
            other => return Err(format!("unknown argument '{other}'\n{USAGE}")),
        }
        index += 1;
    }

    let Some(command) = command else {
        return Err(format!("a command is required\n{USAGE}"));
    };
    let kani_root = kani_root.unwrap_or_else(default_kani_root);
    let kabuto_root = Some(kabuto_root.unwrap_or_else(|| {
        default_kabuto_root().unwrap_or_else(|| PathBuf::from("<kabuto-shell>"))
    }));
    let mut config = BenchConfig::workspace(kani_root, kabuto_root);
    if quick {
        config.apply_quick();
    }
    if let Some(runs) = runs {
        config.runs = runs;
    }
    if let Some(frames) = frames {
        config.frames = frames;
    }
    if no_shell {
        config.include_shell = false;
    }
    config.binary = binary;
    config.qt_bundle = qt_bundle;
    Ok(Some(CliOptions {
        command,
        json,
        output,
        config,
    }))
}

fn set_command(target: &mut Option<BenchCommand>, command: BenchCommand) -> Result<(), String> {
    match target {
        Some(existing) if *existing != command => {
            Err("only one command may be specified".to_string())
        }
        _ => {
            *target = Some(command);
            Ok(())
        }
    }
}

fn run(args: &[String]) -> Result<ExitCode, String> {
    if args.is_empty() {
        eprint!("{USAGE}");
        return Ok(ExitCode::from(2));
    }
    let Some(options) = parse_args(args)? else {
        return Ok(ExitCode::SUCCESS);
    };
    let report = run_report(&options.config, options.command)?;
    let body = if options.json {
        format!("{}\n", report.to_json())
    } else {
        report.render_human()
    };
    match options.output {
        Some(path) => {
            if let Some(parent) = path.parent() {
                if !parent.as_os_str().is_empty() {
                    std::fs::create_dir_all(parent)
                        .map_err(|e| format!("failed to create {}: {e}", parent.display()))?;
                }
            }
            std::fs::write(&path, body)
                .map_err(|e| format!("failed to write {}: {e}", path.display()))?;
        }
        None => print!("{body}"),
    }
    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    match run(&std::env::args().skip(1).collect::<Vec<_>>()) {
        Ok(code) => code,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::from(2)
        }
    }
}
