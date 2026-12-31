//! Pure-Rust parser for declarative QML files.
//!
//! This crate parses the file-level syntax needed by Kani and Kabuto Shell
//! without Qt or any third-party dependency. It produces the public AST in
//! [`ast`] and keeps JavaScript bindings, handlers and function bodies as raw
//! source for a later compilation stage.
//!
//! The parser is adapted from qmlrs's `parser.rs`
//! (<https://github.com/arendjr/qmlrs>), Copyright (c) 2026 Arend van Beelen,
//! MIT License (see `NOTICE` in the repository root). See the repository
//! `NOTICE` for provenance.
//!
//! # Example
//!
//! ```
//! let document = qml_syntax::parse_str(
//!     r#"
//!     pragma ComponentBehavior: Bound
//!     import QtQuick
//!
//!     Item {
//!         property list<string> names: []
//!         component Badge: Rectangle { width: 4 }
//!         onCompleted: { console.log("ready") }
//!     }
//!     "#,
//! )
//! .unwrap();
//!
//! assert_eq!(document.component_behavior(), Some("Bound"));
//! assert_eq!(document.root.properties[0].list_element_type(), Some("string"));
//! assert_eq!(document.root.components[0].base_type(), "Rectangle");
//! assert!(document.root.assignment("onCompleted").is_some());
//! ```

pub mod ast;
pub mod codec;
pub mod error;
mod parser;

pub use ast::*;
pub use codec::{decode_document, encode_document, DecodeError, AST_FORMAT_VERSION, AST_MAGIC};
pub use error::{Error, ParseError, Result};
pub use parser::{parse_object, parse_str};

use std::fs;
use std::path::Path;

/// Parse a QML document from a file on disk.
///
/// I/O failures are reported as [`Error::Io`]; syntax failures carry a
/// 1-based line and column.
pub fn parse_file(path: impl AsRef<Path>) -> Result<Document> {
    let path = path.as_ref();
    let source = fs::read_to_string(path)
        .map_err(|error| Error::io(path, error.to_string()))?;
    parse_str(&source)
}
