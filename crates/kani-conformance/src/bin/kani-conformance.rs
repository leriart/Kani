//! Command-line frontend for `kani-conformance`.
//!
//! Subcommands:
//!   inventory [--root PATH] [--label NAME] [--skip DIR]... [--json]
//!             [--write-doc PATH] [--output PATH] [--top N]
//!   parse [--root PATH]... [--skip DIR]... [PATH...]
//!   soak [--iterations N] [--long] [--real-fixtures N] [--json] [--output PATH]
//!   audit [--root PATH] [--binary PATH] [--json] [--output PATH]
//!
//! Exit codes: 0 success, 1 check failure, 2 usage error.

use std::path::{Path, PathBuf};
use std::process::ExitCode;

use kani_conformance::corpus::{
    KABUTO_SKIPPED_DIRS, collect_qml_files, kani_root, locate_kabuto_root,
};
use kani_conformance::audit::audit_workspace;
use kani_conformance::inventory::scan_root;
use kani_conformance::metrics::{
    DEFAULT_CLK_TCK, MetricSample, MetricSnapshotFile, RegressionThresholds, compare_ab,
    parse_proc_sections, read_live_pid,
};
use kani_conformance::soak::{SoakConfig, run_soak};
use kani_conformance::{CorpusRoot, parse_corpus};

const USAGE: &str = "usage: kani-conformance <command> [options]\n\
\n\
commands:\n\
  inventory [--root PATH] [--label NAME] [--skip DIR]... [--json]\n\
            [--write-doc PATH] [--output PATH] [--top N]\n\
  parse [--root PATH]... [--skip DIR]... [PATH...]\n\
  soak [--iterations N] [--long] [--real-fixtures N] [--json] [--output PATH]\n\
  audit [--root PATH] [--binary PATH] [--json] [--output PATH]\n\
  metrics parse (--pid PID | --status PATH [--smaps PATH] [--stat PATH])\n\
                [--vram-bytes N] [--output PATH]\n\
  metrics compare --baseline FILE --candidate FILE [--hz N] [--json]\n\
                  [--max-rss-percent F] [--max-pss-percent F]\n\
                  [--max-hwm-percent F] [--max-vram-percent F]\n\
                  [--max-threads-percent F] [--max-cpu-percent F]\n";

fn main() -> ExitCode {
    match run(std::env::args().skip(1).collect()) {
        Ok(code) => code,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::from(2)
        }
    }
}

fn run(args: Vec<String>) -> Result<ExitCode, String> {
    let Some(command) = args.first() else {
        eprint!("{USAGE}");
        return Ok(ExitCode::from(2));
    };
    match command.as_str() {
        "inventory" => cmd_inventory(&args[1..]),
        "parse" => cmd_parse(&args[1..]),
        "soak" => cmd_soak(&args[1..]),
        "audit" => cmd_audit(&args[1..]),
        "metrics" => cmd_metrics(&args[1..]),
        "-h" | "--help" | "help" => {
            print!("{USAGE}");
            Ok(ExitCode::SUCCESS)
        }
        other => Err(format!("unknown command '{other}'\n{USAGE}")),
    }
}

fn cmd_inventory(args: &[String]) -> Result<ExitCode, String> {
    let mut root: Option<PathBuf> = None;
    let mut label: Option<String> = None;
    let mut extra_skip: Vec<String> = Vec::new();
    let mut json = false;
    let mut write_doc: Option<PathBuf> = None;
    let mut output: Option<PathBuf> = None;
    let mut top = 20usize;

    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--root" => {
                index += 1;
                root = Some(PathBuf::from(require_arg(args, index, "--root")?));
            }
            "--label" => {
                index += 1;
                label = Some(require_arg(args, index, "--label")?.to_string());
            }
            "--skip" => {
                index += 1;
                extra_skip.push(require_arg(args, index, "--skip")?.to_string());
            }
            "--json" => json = true,
            "--write-doc" => {
                index += 1;
                write_doc = Some(PathBuf::from(require_arg(args, index, "--write-doc")?));
            }
            "--output" => {
                index += 1;
                output = Some(PathBuf::from(require_arg(args, index, "--output")?));
            }
            "--top" => {
                index += 1;
                top = require_arg(args, index, "--top")?
                    .parse()
                    .map_err(|_| "--top expects a positive integer".to_string())?;
            }
            other => return Err(format!("unknown inventory option '{other}'")),
        }
        index += 1;
    }

    let (root, default_label, skip): (PathBuf, String, Vec<&str>) = match root {
        Some(root) => {
            let name = root
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| "corpus".to_string());
            (root, name, Vec::new())
        }
        None => match locate_kabuto_root() {
            CorpusRoot::Found(root) => (
                root,
                "kabuto-shell".to_string(),
                KABUTO_SKIPPED_DIRS.to_vec(),
            ),
            CorpusRoot::Missing(path) => {
                return Err(format!(
                    "kabuto-shell corpus not found at {} (set QML_SYNTAX_KABUTO_ROOT or pass --root)",
                    path.display()
                ));
            }
        },
    };
    let skip: Vec<&str> = skip
        .into_iter()
        .chain(extra_skip.iter().map(String::as_str))
        .collect();
    let label = label.unwrap_or(default_label);
    let inventory = scan_root(&root, &label, &skip)
        .map_err(|error| format!("failed to scan {}: {error}", root.display()))?;

    if let Some(doc_path) = write_doc {
        write_file(&doc_path, &inventory.render_markdown(top))?;
    }

    let body = if json {
        inventory.to_json()
    } else {
        inventory.render_summary()
    };
    match output {
        Some(path) => write_file(&path, &format!("{body}\n"))?,
        None => print!("{body}"),
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_parse(args: &[String]) -> Result<ExitCode, String> {
    let mut roots: Vec<(PathBuf, String, Vec<String>)> = Vec::new();
    let mut extra_skip: Vec<String> = Vec::new();
    let mut positional: Vec<PathBuf> = Vec::new();

    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--root" => {
                index += 1;
                let path = PathBuf::from(require_arg(args, index, "--root")?);
                let label = path
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "corpus".to_string());
                roots.push((path, label, Vec::new()));
            }
            "--skip" => {
                index += 1;
                extra_skip.push(require_arg(args, index, "--skip")?.to_string());
            }
            other if other.starts_with('-') => {
                return Err(format!("unknown parse option '{other}'"));
            }
            path => positional.push(PathBuf::from(path)),
        }
        index += 1;
    }

    if roots.is_empty() && positional.is_empty() {
        roots.push((kani_root(), "kani".to_string(), Vec::new()));
        match locate_kabuto_root() {
            CorpusRoot::Found(path) => roots.push((
                path,
                "kabuto-shell".to_string(),
                KABUTO_SKIPPED_DIRS
                    .iter()
                    .map(|dir| dir.to_string())
                    .collect(),
            )),
            CorpusRoot::Missing(path) => {
                eprintln!(
                    "note: kabuto-shell corpus not found at {} (set QML_SYNTAX_KABUTO_ROOT to enable)",
                    path.display()
                );
            }
        }
    }

    for path in positional {
        if path.is_file() {
            match qml_syntax::parse_file(&path) {
                Ok(document) => println!(
                    "{}: ok ({} imports, root {})",
                    path.display(),
                    document.imports.len(),
                    document.root.type_name
                ),
                Err(error) => {
                    eprintln!("{}: {error}", path.display());
                    return Ok(ExitCode::FAILURE);
                }
            }
        } else {
            let label = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| "corpus".to_string());
            roots.push((path, label, Vec::new()));
        }
    }

    let mut failed = false;
    for (path, label, mut skips) in roots {
        skips.extend(extra_skip.iter().cloned());
        if !path.is_dir() {
            eprintln!("{label}: corpus root {} is not a directory", path.display());
            failed = true;
            continue;
        }
        let skip_refs: Vec<&str> = skips.iter().map(String::as_str).collect();
        let files = collect_qml_files(&path, &skip_refs)
            .map_err(|error| format!("failed to walk {}: {error}", path.display()))?;
        let report = parse_corpus(&path, &label, &skip_refs)
            .map_err(|error| format!("failed to parse {}: {error}", path.display()))?;
        println!(
            "{label}: scanned {} files, {} parse failures",
            files.len(),
            report.failures.len()
        );
        for failure in &report.failures {
            eprintln!("  {}: {}", failure.file, failure.error);
        }
        if !report.is_ok() {
            failed = true;
        }
    }

    Ok(if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}

fn cmd_soak(args: &[String]) -> Result<ExitCode, String> {
    let mut long = false;
    let mut iterations: Option<usize> = None;
    let mut real_fixtures: Option<usize> = None;
    let mut json = false;
    let mut output: Option<PathBuf> = None;

    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--long" => long = true,
            "--iterations" => {
                index += 1;
                iterations = Some(
                    require_arg(args, index, "--iterations")?
                        .parse()
                        .map_err(|_| "--iterations expects a positive integer".to_string())?,
                );
            }
            "--real-fixtures" => {
                index += 1;
                real_fixtures = Some(
                    require_arg(args, index, "--real-fixtures")?
                        .parse()
                        .map_err(|_| "--real-fixtures expects a positive integer".to_string())?,
                );
            }
            "--json" => json = true,
            "--output" => {
                index += 1;
                output = Some(PathBuf::from(require_arg(args, index, "--output")?));
            }
            other => return Err(format!("unknown soak option '{other}'")),
        }
        index += 1;
    }

    let mut config = if long {
        SoakConfig::long()
    } else {
        SoakConfig::default()
    };
    if let Some(iterations) = iterations {
        if iterations == 0 {
            return Err("--iterations expects a positive integer".to_string());
        }
        config.iterations = iterations;
    }
    if let Some(real_fixtures) = real_fixtures {
        if real_fixtures == 0 {
            return Err("--real-fixtures expects a positive integer".to_string());
        }
        config.real_fixture_iterations = real_fixtures;
    }

    let outcome = run_soak(&config);
    let body = if json {
        outcome.to_json()
    } else {
        outcome.render_summary()
    };
    match output {
        Some(path) => write_file(&path, &format!("{body}\n"))?,
        None => print!("{body}"),
    }
    Ok(if outcome.passed() {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    })
}

fn cmd_audit(args: &[String]) -> Result<ExitCode, String> {
    let mut root: Option<PathBuf> = None;
    let mut binary: Option<PathBuf> = None;
    let mut json = false;
    let mut output: Option<PathBuf> = None;

    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--root" => {
                index += 1;
                root = Some(PathBuf::from(require_arg(args, index, "--root")?));
            }
            "--binary" => {
                index += 1;
                binary = Some(PathBuf::from(require_arg(args, index, "--binary")?));
            }
            "--json" => json = true,
            "--output" => {
                index += 1;
                output = Some(PathBuf::from(require_arg(args, index, "--output")?));
            }
            other => return Err(format!("unknown audit option '{other}'")),
        }
        index += 1;
    }

    let root = root.unwrap_or_else(kani_root);
    let report = audit_workspace(&root, binary.as_deref());
    let body = if json {
        report.to_json()
    } else {
        report.render_summary()
    };
    match output {
        Some(path) => write_file(&path, &format!("{body}\n"))?,
        None => print!("{body}"),
    }
    Ok(if report.failed() {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}

fn cmd_metrics(args: &[String]) -> Result<ExitCode, String> {
    let Some(subcommand) = args.first() else {
        return Err(format!("metrics requires a subcommand\n{USAGE}"));
    };
    match subcommand.as_str() {
        "parse" => cmd_metrics_parse(&args[1..]),
        "compare" => cmd_metrics_compare(&args[1..]),
        other => Err(format!("unknown metrics subcommand '{other}'")),
    }
}

fn cmd_metrics_parse(args: &[String]) -> Result<ExitCode, String> {
    let mut pid: Option<u32> = None;
    let mut status: Option<PathBuf> = None;
    let mut smaps: Option<PathBuf> = None;
    let mut stat: Option<PathBuf> = None;
    let mut vram_bytes: Option<u64> = None;
    let mut output: Option<PathBuf> = None;

    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--pid" => {
                index += 1;
                pid = Some(
                    require_arg(args, index, "--pid")?
                        .parse()
                        .map_err(|_| "--pid expects a positive integer".to_string())?,
                );
            }
            "--status" => {
                index += 1;
                status = Some(PathBuf::from(require_arg(args, index, "--status")?));
            }
            "--smaps" => {
                index += 1;
                smaps = Some(PathBuf::from(require_arg(args, index, "--smaps")?));
            }
            "--stat" => {
                index += 1;
                stat = Some(PathBuf::from(require_arg(args, index, "--stat")?));
            }
            "--vram-bytes" => {
                index += 1;
                vram_bytes = Some(
                    require_arg(args, index, "--vram-bytes")?
                        .parse()
                        .map_err(|_| "--vram-bytes expects an integer".to_string())?,
                );
            }
            "--output" => {
                index += 1;
                output = Some(PathBuf::from(require_arg(args, index, "--output")?));
            }
            other => return Err(format!("unknown metrics parse option '{other}'")),
        }
        index += 1;
    }

    let proc = if let Some(pid) = pid {
        if status.is_some() || smaps.is_some() || stat.is_some() {
            return Err("--pid cannot be combined with --status/--smaps/--stat".to_string());
        }
        read_live_pid(pid).map_err(|error| error.to_string())?
    } else {
        let status_path = status.ok_or_else(|| {
            "metrics parse requires --pid or --status PATH".to_string()
        })?;
        let status_text = read_text(&status_path)?;
        let smaps_text = match smaps {
            Some(path) => Some(read_text(&path)?),
            None => None,
        };
        let stat_text = match stat {
            Some(path) => Some(read_text(&path)?),
            None => None,
        };
        parse_proc_sections(&status_text, smaps_text.as_deref(), stat_text.as_deref())
            .map_err(|error| error.to_string())?
    };

    let snapshot = MetricSnapshotFile::new(vec![MetricSample { proc, vram_bytes }]);
    let body = snapshot.to_json();
    match output {
        Some(path) => write_file(&path, &format!("{body}\n"))?,
        None => println!("{body}"),
    }
    Ok(ExitCode::SUCCESS)
}

fn cmd_metrics_compare(args: &[String]) -> Result<ExitCode, String> {
    let mut baseline: Option<PathBuf> = None;
    let mut candidate: Option<PathBuf> = None;
    let mut hz = DEFAULT_CLK_TCK;
    let mut json = false;
    let mut thresholds = RegressionThresholds::default();

    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--baseline" => {
                index += 1;
                baseline = Some(PathBuf::from(require_arg(args, index, "--baseline")?));
            }
            "--candidate" => {
                index += 1;
                candidate = Some(PathBuf::from(require_arg(args, index, "--candidate")?));
            }
            "--hz" => {
                index += 1;
                hz = require_arg(args, index, "--hz")?
                    .parse()
                    .map_err(|_| "--hz expects a positive integer".to_string())?;
            }
            "--json" => json = true,
            "--max-rss-percent" => set_threshold(args, &mut index, &mut thresholds.max_rss_increase_pct)?,
            "--max-pss-percent" => set_threshold(args, &mut index, &mut thresholds.max_pss_increase_pct)?,
            "--max-hwm-percent" => set_threshold(args, &mut index, &mut thresholds.max_hwm_increase_pct)?,
            "--max-vram-percent" => {
                set_threshold(args, &mut index, &mut thresholds.max_vram_increase_pct)?
            }
            "--max-threads-percent" => {
                set_threshold(args, &mut index, &mut thresholds.max_threads_increase_pct)?
            }
            "--max-cpu-percent" => set_threshold(args, &mut index, &mut thresholds.max_cpu_increase_pct)?,
            other => return Err(format!("unknown metrics compare option '{other}'")),
        }
        index += 1;
    }

    let baseline_path =
        baseline.ok_or_else(|| "metrics compare requires --baseline FILE".to_string())?;
    let candidate_path =
        candidate.ok_or_else(|| "metrics compare requires --candidate FILE".to_string())?;
    let baseline_text = read_text(&baseline_path)?;
    let candidate_text = read_text(&candidate_path)?;
    let baseline_file = MetricSnapshotFile::from_json(&baseline_text)
        .map_err(|error| format!("invalid baseline snapshot: {error}"))?;
    let candidate_file = MetricSnapshotFile::from_json(&candidate_text)
        .map_err(|error| format!("invalid candidate snapshot: {error}"))?;
    let report = compare_ab(
        &baseline_file.samples,
        &candidate_file.samples,
        &thresholds,
        hz,
    )
    .map_err(|error| error.to_string())?;

    if json {
        print!(
            "{}",
            serde_json::to_string_pretty(&report).expect("report is serializable")
        );
    } else {
        print!("{}", report.render_summary());
    }
    Ok(if report.regressed() {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    })
}

fn set_threshold(
    args: &[String],
    index: &mut usize,
    target: &mut f64,
) -> Result<(), String> {
    *index += 1;
    let raw = require_arg(args, *index, "threshold")?;
    *target = raw
        .parse()
        .map_err(|_| format!("invalid threshold '{raw}'"))?;
    Ok(())
}

fn read_text(path: &Path) -> Result<String, String> {
    std::fs::read_to_string(path)
        .map_err(|error| format!("failed to read {}: {error}", path.display()))
}

fn require_arg<'a>(args: &'a [String], index: usize, option: &str) -> Result<&'a str, String> {
    args.get(index)
        .map(String::as_str)
        .ok_or_else(|| format!("{option} requires a value"))
}

fn write_file(path: &Path, contents: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent)
                .map_err(|error| format!("failed to create {}: {error}", parent.display()))?;
        }
    }
    std::fs::write(path, contents)
        .map_err(|error| format!("failed to write {}: {error}", path.display()))
}
