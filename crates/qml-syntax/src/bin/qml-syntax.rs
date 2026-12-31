//! Minimal command-line frontend for `qml-syntax`.
//!
//! Usage:
//!   qml-syntax [--dump] <file.qml>...
//!
//! Exits non-zero if any file fails to parse.

use std::process::ExitCode;

fn main() -> ExitCode {
    let mut dump = false;
    let mut failed = false;
    let mut files = Vec::new();

    for arg in std::env::args().skip(1) {
        if arg == "--dump" {
            dump = true;
        } else if arg == "-h" || arg == "--help" {
            println!("usage: qml-syntax [--dump] <file.qml>...");
            return ExitCode::SUCCESS;
        } else {
            files.push(arg);
        }
    }

    if files.is_empty() {
        eprintln!("usage: qml-syntax [--dump] <file.qml>...");
        return ExitCode::from(2);
    }

    for file in files {
        match qml_syntax::parse_file(&file) {
            Ok(document) => {
                if dump {
                    println!("{document:#?}");
                } else {
                    println!(
                        "{file}: ok ({} imports, {} pragmas, root {})",
                        document.imports.len(),
                        document.pragmas.len(),
                        document.root.type_name
                    );
                }
            }
            Err(error) => {
                eprintln!("{file}: {error}");
                failed = true;
            }
        }
    }

    if failed {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
