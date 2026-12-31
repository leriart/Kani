use std::fs;
use std::path::{Path, PathBuf};

fn collect_qml(root: &Path, extra_skipped: &[&str], out: &mut Vec<PathBuf>) {
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(_) => return,
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if path.is_dir() {
            if matches!(
                name.as_ref(),
                "target" | "dist" | ".git" | "node_modules" | "tmp"
            ) || extra_skipped.contains(&name.as_ref())
            {
                continue;
            }
            collect_qml(&path, extra_skipped, out);
        } else if path.extension().is_some_and(|ext| ext == "qml") {
            out.push(path);
        }
    }
}

fn parse_corpus(label: &str, root: &Path, extra_skipped: &[&str]) -> Vec<String> {
    let mut files = Vec::new();
    collect_qml(root, extra_skipped, &mut files);
    files.sort();

    let mut failures = Vec::new();
    for file in &files {
        if let Err(error) = qml_syntax::parse_file(file) {
            failures.push(format!("{}: {error}", file.display()));
        }
    }

    println!(
        "{label}: parsed {} QML files, {} failures",
        files.len(),
        failures.len()
    );
    assert!(
        !files.is_empty(),
        "{label}: no .qml files found under {}",
        root.display()
    );
    failures
}

#[test]
fn parses_kani_and_kabuto_qml_corpus() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let kani_root = manifest_dir
        .parent()
        .and_then(Path::parent)
        .expect("crates/qml-syntax lives inside the Kani workspace")
        .to_path_buf();

    let mut failures = parse_corpus("kani", &kani_root, &[]);

    let kabuto_root = std::env::var_os("QML_SYNTAX_KABUTO_ROOT")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            kani_root
                .parent()
                .map(|parent| parent.join("kabuto-shell"))
                .unwrap_or_else(|| PathBuf::from("/home/lerit/Documentos/GitHub/kabuto-shell"))
        });

    if kabuto_root.is_dir() {
        failures.extend(parse_corpus(
            "kabuto-shell",
            &kabuto_root,
            &["tests", "docs", "docs-test"],
        ));
    } else {
        eprintln!(
            "kabuto-shell corpus not found at {} (set QML_SYNTAX_KABUTO_ROOT to enable)",
            kabuto_root.display()
        );
    }

    assert!(
        failures.is_empty(),
        "{} QML files failed to parse:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
